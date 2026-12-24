//! From the syntax tree to a ClickHouse statement: finds what every name means,
//! checks functions and types, and builds the statement as a tree.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone as _, Utc};
use uuid::Uuid;

use crate::dates::DateRange;
use crate::filters::{Filters, Rules, Scope as FilterScope};

use super::ast::{self, ArithmeticOp, CompareOp, Constant, Expr, ExprKind};
use super::bots;
use super::channel::{Entry, channel_type};
use super::error::{Error, Result, Span};
use super::functions::{self, Kind};
use super::macros;
use super::schema::*;
use super::sql::{self, *};
use super::stack::with_stack;
use super::types::{Base, Type};

/// How to compile a query.
#[derive(Debug, Clone)]
pub struct Options {
    /// Rows of queries without `LIMIT`.
    pub default_limit: u64,
    /// Larger limits are lowered to this.
    pub max_limit: u64,
    /// What `{filters}` stands for. Without it, the placeholder is an error.
    pub filters: Option<Filters>,
    /// What relative dates in the filters count from.
    pub now: DateTime<Utc>,
    /// Whether events have the columns of the table with the JSON of small properties. For
    /// queries that the server writes itself, never for typed ones: `p_custom` and `p_dollar`.
    pub own_columns: bool,
}

impl Default for Options {
    fn default() -> Self {
        // As in PostHog.
        Self {
            default_limit: 100,
            max_limit: 50_000,
            filters: None,
            now: Utc::now(),
            own_columns: false,
        }
    }
}

/// A statement that reads only the data of one team.
#[derive(Debug, Clone, PartialEq)]
pub struct Compiled {
    pub sql: String,
    /// Values of `{p0:String}` and so on.
    pub params: Params,
    /// Names of the columns of the result.
    pub columns: Vec<String>,
    /// If the limit is not from the query itself, the statement asks for one row more
    /// than this, to know whether there are more.
    pub limit: Option<u64>,
    /// Generated names and what they stand for, to translate messages.
    pub(crate) labels: Vec<(Name, String)>,
    whole_json: bool,
    /// A missing value is found in a subquery that has one, as in PostHog.
    pub(crate) finds_null: bool,
}

impl Compiled {
    /// Whether it looks for a property that is only in the JSON of all properties, which is
    /// most of the table `events`. Over months this takes minutes. A query that only shows
    /// the JSON of some events does not count.
    pub fn reads_whole_json(&self) -> bool {
        self.whole_json
    }

    /// For the few statements that HogQL cannot say. They must name the team themselves.
    pub(crate) fn of_sql(sql: String, params: Vec<super::Param>, columns: &[&str]) -> Self {
        Self {
            sql,
            params: Params(params),
            columns: columns.iter().map(|name| (*name).to_owned()).collect(),
            limit: None,
            labels: vec![],
            whole_json: false,
            finds_null: false,
        }
    }
}

/// More expressions than this are refused, with every copy counted: `WITH 1 AS a,
/// a + a AS b, ...` doubles with every step.
const MAX_NODES: usize = 100_000;
/// More tables in one `SELECT` are refused.
const MAX_TABLES: usize = 100;
/// Trees that are built in code can be a little deeper than those of the parser.
const MAX_DEPTH: usize = 200;

pub fn compile(query: &ast::Query, env: &Environment, options: &Options) -> Result<Compiled> {
    with_stack(|| compile_here(query, env, options))
}

fn compile_here(query: &ast::Query, env: &Environment, options: &Options) -> Result<Compiled> {
    let mut compiler = Compiler {
        shared: Shared {
            env,
            params: Values::default(),
            made: 0,
            labels: vec![],
            whole_json: false,
            finds_null: false,
            own_columns: options.own_columns,
        },
        scopes: vec![],
        withs: vec![],
        lambdas: vec![],
        depth: 0,
        nodes: 0,
        aggregates: Aggregates::Allowed,
        options,
    };
    let (compiled, columns) = compiler.root(query)?;
    let (statement, limit) = compiled;
    let Shared {
        params,
        labels,
        whole_json,
        finds_null,
        ..
    } = compiler.shared;
    let (sql, params) = Writer::write(&statement, &params).ok_or_else(|| too_large(query.span))?;
    Ok(Compiled {
        sql,
        params,
        columns,
        limit,
        labels,
        whole_json,
        finds_null,
    })
}

fn too_large(span: Span) -> Error {
    Error::new("The query is too large.", span)
        .suggest("Use `WITH name AS (SELECT ...)` for parts that are used often.")
}

struct Typed {
    sql: Sql,
    kind: Type,
}

impl Typed {
    fn new(sql: Sql, kind: Type) -> Self {
        Self { sql, kind }
    }
}

/// A column that a query gives to the query around it.
#[derive(Clone)]
struct Output {
    label: String,
    name: Name,
    kind: Type,
}

/// The columns of a subquery, by name.
struct Columns {
    list: Vec<Output>,
    /// Position, or `None` if several columns have the name.
    by_label: HashMap<String, Option<usize>>,
}

impl Columns {
    fn new(list: Vec<Output>) -> Self {
        let mut by_label = HashMap::new();
        for (index, column) in list.iter().enumerate() {
            let place = by_label.entry(column.label.clone());
            place.and_modify(|at| *at = None).or_insert(Some(index));
        }
        Self { list, by_label }
    }
}

enum Binding {
    Table(Option<String>, Box<TableUse>),
    Query(Option<String>, Name, Columns),
}

impl Binding {
    fn alias(&self) -> Option<&str> {
        match self {
            Self::Table(alias, _) | Self::Query(alias, ..) => alias.as_deref(),
        }
    }
}

/// Names that are visible in one `SELECT`.
#[derive(Default)]
struct Scope {
    bindings: Vec<Binding>,
    aliases: HashMap<String, (Name, Type)>,
    windows: HashMap<String, Name>,
    /// Columns of `USING`, which are the same in both tables.
    shared: HashSet<String>,
    /// Conditions of joins: NULL never matches there, as in SQL.
    in_join: bool,
}

#[derive(Clone)]
struct With {
    label: String,
    value: WithValue,
}

#[derive(Clone)]
enum WithValue {
    Query(Name, Vec<Output>),
    /// Compiled at every use, with the names that came before it.
    Expr(Expr),
}

#[derive(Clone, Copy, PartialEq)]
enum Aggregates {
    Allowed,
    /// With the name of the clause.
    Refused(&'static str),
}

/// One side of a comparison.
struct Operand {
    value: Typed,
    /// If the query has it as a constant.
    constant: Option<Constant>,
    span: Span,
}

struct Compiler<'a> {
    shared: Shared<'a>,
    scopes: Vec<Scope>,
    withs: Vec<With>,
    lambdas: Vec<(String, Name)>,
    depth: usize,
    nodes: usize,
    aggregates: Aggregates,
    options: &'a Options,
}

type Limited = (sql::Query, Option<u64>);

impl Compiler<'_> {
    // Queries

    fn root(&mut self, query: &ast::Query) -> Result<(Limited, Vec<String>)> {
        let (mut statement, outputs) = self.query(query, true)?;
        let own = match &query.limit {
            Some(limit) => Some(self.row_count(limit)?),
            None => None,
        };
        let rows = own
            .unwrap_or(self.options.default_limit)
            .min(self.options.max_limit);
        let cut = (own != Some(rows)).then_some(rows);
        let asked = Sql::Int(i64::try_from(rows + u64::from(cut.is_some())).unwrap_or(i64::MAX));
        if matches!(statement.body, Body::Set(..)) {
            // A limit after the last part would only be for that part.
            statement = self.wrap(statement, &outputs, query.span)?.0;
        }
        statement.limit = Some(asked);
        if let Some(state) = outputs
            .iter()
            .find(|output| output.kind.base == Base::State)
        {
            let message = format!("`{}` is an unfinished aggregation.", state.label);
            return Err(Error::new(message, query.span)
                .suggest("Finish it with `Merge`, as in `uniqMerge(uniqState(x))`."));
        }
        let columns = outputs.into_iter().map(|output| output.label).collect();
        Ok(((statement, cut), columns))
    }

    /// `SELECT` all columns of the statement, which gets a name.
    fn wrap(
        &mut self,
        statement: sql::Query,
        outputs: &[Output],
        span: Span,
    ) -> Result<(sql::Query, Name)> {
        self.charge(outputs.len(), span)?;
        let name = self.shared.name('q');
        let columns = outputs.iter().map(|output| {
            let column = Sql::Column(name, output.name);
            (column, output.name)
        });
        let select = Select {
            columns: columns.collect(),
            from: Some(Source::Query(Box::new(statement), name)),
            ..Select::default()
        };
        Ok((sql::query(select), name))
    }

    /// `finished` is for results that leave ClickHouse or meet those of other
    /// queries: times are then in the time zone of the team.
    fn query(&mut self, query: &ast::Query, finished: bool) -> Result<(sql::Query, Vec<Output>)> {
        self.deeper(query.span, |this| {
            let known = this.withs.len();
            let lambdas = std::mem::take(&mut this.lambdas);
            let aggregates = std::mem::replace(&mut this.aggregates, Aggregates::Allowed);
            let mut with = Vec::new();
            for cte in &query.with {
                let value = match &cte.value {
                    ast::CteValue::Expr(expr) => WithValue::Expr(expr.clone()),
                    ast::CteValue::Query(query) => {
                        let (statement, outputs) = this.query(query, false)?;
                        let name = this.shared.name('w');
                        this.shared.labels.push((name, cte.name.clone()));
                        with.push((name, statement));
                        WithValue::Query(name, outputs)
                    }
                };
                let label = cte.name.clone();
                this.withs.push(With { label, value });
            }
            let result = match &query.body {
                ast::Body::Select(select) => this.select(select, query, finished),
                ast::Body::Set { op, queries } => this.set(*op, queries, query),
            };
            this.withs.truncate(known);
            this.lambdas = lambdas;
            this.aggregates = aggregates;
            let (mut statement, outputs) = result?;
            if !with.is_empty() && matches!(statement.body, Body::Set(..)) {
                // `WITH` belongs to one `SELECT`, not to a union.
                statement = this.wrap(statement, &outputs, query.span)?.0;
            }
            statement.with = with;
            Ok((statement, outputs))
        })
    }

    fn set(
        &mut self,
        op: ast::SetOp,
        queries: &[ast::Query],
        whole: &ast::Query,
    ) -> Result<(sql::Query, Vec<Output>)> {
        let mut parts = Vec::new();
        let mut outputs: Vec<Output> = Vec::new();
        for query in queries {
            let (part, columns) = self.query(query, true)?;
            if !parts.is_empty() {
                if columns.len() != outputs.len() {
                    let (first, other) = (outputs.len(), columns.len());
                    let message = format!("The first query has {first} columns, this one {other}.");
                    return Err(Error::new(message, query.span));
                }
                for (output, column) in outputs.iter_mut().zip(columns) {
                    output.kind.nullable |= column.kind.nullable;
                    if output.kind.base != column.kind.base {
                        output.kind.base = Base::Unknown;
                    }
                }
            } else {
                outputs = columns;
            }
            parts.push(part);
        }
        let op = match op {
            ast::SetOp::UnionAll => "UNION ALL",
            ast::SetOp::UnionDistinct => "UNION DISTINCT",
            ast::SetOp::Intersect => "INTERSECT",
            ast::SetOp::Except => "EXCEPT",
        };
        let statement = sql::Query {
            body: Body::Set(op, parts),
            ..sql::Query::default()
        };
        let plain = whole.order_by.is_empty()
            && whole.limit.is_none()
            && whole.offset.is_none()
            && whole.limit_by.is_none();
        if plain {
            return Ok((statement, outputs));
        }
        let (mut statement, name) = self.wrap(statement, &outputs, whole.span)?;
        self.scopes.push(Scope {
            bindings: vec![Binding::Query(None, name, Columns::new(outputs.clone()))],
            ..Scope::default()
        });
        let columns: Vec<Name> = outputs.iter().map(|output| output.name).collect();
        let result = self.tail(whole, &mut statement, &columns);
        self.scopes.pop();
        result?;
        Ok((statement, outputs))
    }

    fn select(
        &mut self,
        select: &ast::Select,
        whole: &ast::Query,
        finished: bool,
    ) -> Result<(sql::Query, Vec<Output>)> {
        self.scopes.push(Scope::default());
        let result = self.select_in_scope(select, whole, finished);
        let scope = self.scopes.pop().unwrap_or_default();
        let (mut statement, outputs) = result?;
        // Only now it is known which columns of each table are used.
        if let Body::Select(select) = &mut statement.body {
            let env = self.shared.env;
            for (index, binding) in scope.bindings.into_iter().enumerate() {
                let Binding::Table(_, table) = binding else {
                    continue;
                };
                let source = match index {
                    0 => select.from.as_mut(),
                    _ => select.joins.get_mut(index - 1).map(|join| &mut join.source),
                };
                if let Some(source) = source {
                    *source = table.finish(env);
                }
            }
        }
        Ok((statement, outputs))
    }

    fn scope(&mut self) -> &mut Scope {
        if self.scopes.is_empty() {
            self.scopes.push(Scope::default());
        }
        let last = self.scopes.len() - 1;
        &mut self.scopes[last]
    }

    fn select_in_scope(
        &mut self,
        select: &ast::Select,
        whole: &ast::Query,
        finished: bool,
    ) -> Result<(sql::Query, Vec<Output>)> {
        let mut out = Select {
            distinct: select.distinct,
            ..Select::default()
        };
        if let Some(from) = &select.from {
            out.from = Some(self.table(&from.table)?);
            for join in &from.joins {
                let source = self.table(&join.table)?;
                let (kind, on) = self.join(join)?;
                out.joins.push(Join { kind, source, on });
            }
        }
        if let Some(join) = &select.array_join {
            let mut columns = Vec::new();
            for column in &join.columns {
                let label = column.name();
                let array = self.expr(&column.expr)?;
                let name = self.alias(label, Type::UNKNOWN);
                columns.push((array.sql, name));
            }
            out.array_join = Some((join.left, columns));
        }
        for (label, _) in &select.windows {
            let name = self.shared.name('v');
            self.scope().windows.insert(label.clone(), name);
        }
        let mut outputs = Vec::new();
        for column in &select.columns {
            self.column(column, finished, &mut out, &mut outputs)?;
        }
        if let Some(filter) = &select.filter {
            let filter = self.without_aggregates("WHERE", |this| this.condition(filter))?;
            self.limit_reading(&filter.sql);
            out.filter = Some(filter.sql);
        }
        let names: Vec<Name> = out.columns.iter().map(|(_, name)| *name).collect();
        for by in &select.group_by {
            let by =
                self.without_aggregates("GROUP BY", |this| this.position_or_expr(by, &names))?;
            out.group_by.push(by);
        }
        if let Some(having) = &select.having {
            out.having = Some(self.condition(having)?.sql);
        }
        for (label, window) in &select.windows {
            let window = self.window(window)?;
            if let Some(name) = self.scope().windows.get(label).copied() {
                out.windows.push((name, window));
            }
        }
        if let Some(qualify) = &select.qualify {
            out.qualify = Some(self.condition(qualify)?.sql);
        }
        let mut statement = sql::query(out);
        self.tail(whole, &mut statement, &names)?;
        Ok((statement, outputs))
    }

    /// `ORDER BY`, `LIMIT` and so on.
    fn tail(&mut self, query: &ast::Query, out: &mut sql::Query, columns: &[Name]) -> Result<()> {
        for order in &query.order_by {
            out.order_by.push(sql::OrderBy {
                by: self.position_or_expr(&order.expr, columns)?,
                descending: order.descending,
                nulls_first: order.nulls_first,
            });
        }
        if let Some(limit_by) = &query.limit_by {
            let limit = self.row_count(&limit_by.limit)?;
            let offset = match &limit_by.offset {
                Some(offset) => Some(rows(self.row_count(offset)?)),
                None => None,
            };
            let mut by = Vec::new();
            for expr in &limit_by.by {
                by.push(self.position_or_expr(expr, columns)?);
            }
            out.limit_by = Some((rows(limit), offset, by));
        }
        if let Some(limit) = &query.limit {
            out.limit = Some(rows(self.row_count(limit)?));
        }
        if let Some(offset) = &query.offset {
            out.offset = Some(rows(self.row_count(offset)?));
        }
        Ok(())
    }

    fn row_count(&mut self, expr: &Expr) -> Result<u64> {
        let number = match &expr.kind {
            ExprKind::Constant(Constant::Int(number)) => u64::try_from(*number).ok(),
            // Variables can have numbers as text.
            ExprKind::Constant(Constant::String(text)) => text.parse().ok(),
            ExprKind::Constant(Constant::Float(number))
                if number.fract() == 0.0 && *number >= 0.0 =>
            {
                Some(*number as u64)
            }
            _ => None,
        };
        number.ok_or_else(|| {
            Error::new("The limit and offset must be whole numbers.", expr.span)
                .suggest("Write a number, such as `LIMIT 100`.")
        })
    }

    /// `GROUP BY 1` is the first column.
    fn position_or_expr(&mut self, expr: &Expr, columns: &[Name]) -> Result<Sql> {
        let ExprKind::Constant(Constant::Int(position)) = expr.kind else {
            return Ok(self.raw(expr)?.sql);
        };
        let index = usize::try_from(position)
            .ok()
            .and_then(|n| n.checked_sub(1));
        match index.and_then(|index| columns.get(index)) {
            Some(name) => Ok(Sql::Name(*name)),
            None => {
                let message = format!("There is no column number {position}.");
                Err(Error::new(message, expr.span))
            }
        }
    }

    fn alias(&mut self, label: String, kind: Type) -> Name {
        let name = self.shared.name('c');
        self.shared.labels.push((name, label.clone()));
        self.scope().aliases.insert(label, (name, kind));
        name
    }

    fn column(
        &mut self,
        column: &ast::Column,
        finished: bool,
        out: &mut Select,
        outputs: &mut Vec<Output>,
    ) -> Result<()> {
        if let ExprKind::Asterisk { table } = &column.expr.kind {
            return self.star(table.as_deref(), column.expr.span, finished, out, outputs);
        }
        let value = match finished {
            true => self.expr(&column.expr)?,
            false => self.raw(&column.expr)?,
        };
        let label = column.name();
        let kind = value.kind;
        let name = match &column.alias {
            // From here on, the alias hides a column with the same name.
            Some(alias) => {
                let taken = ["true", "false", "null"];
                if taken.iter().any(|word| word.eq_ignore_ascii_case(alias)) {
                    let message = format!("`{alias}` cannot be the name of a column.");
                    return Err(Error::new(message, column.expr.span));
                }
                self.alias(alias.clone(), kind)
            }
            None => {
                let name = self.shared.name('c');
                self.shared.labels.push((name, label.clone()));
                name
            }
        };
        out.columns.push((value.sql, name));
        outputs.push(Output { label, name, kind });
        Ok(())
    }

    fn star(
        &mut self,
        table: Option<&str>,
        span: Span,
        finished: bool,
        out: &mut Select,
        outputs: &mut Vec<Output>,
    ) -> Result<()> {
        let mut found = Vec::new();
        for (index, binding) in self.scope().bindings.iter().enumerate() {
            if table.is_some_and(|table| binding.alias() != Some(table)) {
                continue;
            }
            match binding {
                Binding::Table(_, used) => {
                    found.extend(used.star().map(|name| (index, name.to_owned(), None)));
                }
                Binding::Query(_, name, columns) => {
                    let columns = columns.list.iter().map(|column| {
                        let sql = Sql::Column(*name, column.name);
                        let value = Some((sql, column.kind));
                        (index, column.label.clone(), value)
                    });
                    found.extend(columns);
                }
            }
        }
        if found.is_empty() {
            return Err(match table {
                Some(table) => self.unknown_table(table, span),
                None => Error::new("`*` needs a `FROM`.", span),
            });
        }
        // Names can be long too, and every level of subqueries has them again.
        let cost = found.iter().map(|(_, label, _)| 1 + label.len() / 50).sum();
        self.charge(cost, span)?;
        for (index, label, value) in found {
            let value = match value {
                Some((sql, kind)) => Typed::new(sql, kind),
                None => self.table_column(index, &[Key::Name(label.clone())], span)?,
            };
            let value = match finished {
                true => self.in_zone(value),
                false => value,
            };
            let name = self.shared.name('c');
            self.shared.labels.push((name, label.clone()));
            out.columns.push((value.sql, name));
            let kind = value.kind;
            outputs.push(Output { label, name, kind });
        }
        Ok(())
    }

    // Tables

    /// Adds the table to the scope. A table of the schema is a placeholder in the
    /// result, until all its columns are known.
    fn table(&mut self, table: &ast::TableRef) -> Result<Source> {
        let alias = table.alias.clone();
        let label = match (&alias, &table.source) {
            (Some(alias), _) => Some(alias.clone()),
            (None, ast::TableSource::Name(name)) => {
                let name = name.strip_prefix("posthog.").unwrap_or(name);
                Some(name.to_owned())
            }
            (None, ast::TableSource::Query(_)) => None,
        };
        let known = |binding: &Binding| label.is_some() && binding.alias() == label.as_deref();
        if self.scope().bindings.iter().any(known) {
            let label = label.unwrap_or_default();
            return Err(
                Error::new(format!("Two tables are called `{label}`."), table.span)
                    .suggest("Give them names with `AS`."),
            );
        }
        if self.scope().bindings.len() == MAX_TABLES {
            let message = format!("A query can join at most {MAX_TABLES} tables.");
            return Err(Error::new(message, table.span));
        }
        let name = self.shared.name('t');
        if let Some(label) = &label {
            self.shared.labels.push((name, label.clone()));
        }
        let (source, binding) = match &table.source {
            ast::TableSource::Query(query) => {
                let (query, outputs) = self.query(query, false)?;
                let binding = Binding::Query(label, name, Columns::new(outputs));
                (Source::Query(Box::new(query), name), binding)
            }
            ast::TableSource::Name(text) => {
                let with = self.withs.iter().rev().find(|with| with.label == *text);
                match with.map(|with| &with.value) {
                    Some(WithValue::Query(query, outputs)) => {
                        let source = Source::With(*query, name);
                        let outputs = outputs.clone();
                        self.charge(outputs.len(), table.span)?;
                        (source, Binding::Query(label, name, Columns::new(outputs)))
                    }
                    Some(WithValue::Expr(_)) => {
                        let message = format!("`{text}` is a value, not a table.");
                        return Err(Error::new(message, table.span)
                            .suggest(format!("Write `WITH {text} AS (SELECT ...)`.")));
                    }
                    None if macros::AI_EVENTS.contains(&text.as_str())
                        || macros::DISTINCT_IDS.contains(&text.as_str()) =>
                    {
                        let made = match macros::AI_EVENTS.contains(&text.as_str()) {
                            true => macros::ai_events()?,
                            false => macros::distinct_ids()?,
                        };
                        let (query, outputs) = self.query(&made, false)?;
                        let binding = Binding::Query(label, name, Columns::new(outputs));
                        (Source::Query(Box::new(query), name), binding)
                    }
                    None => {
                        // PostHog's tables before duplicates are left out.
                        let raw = || text.strip_prefix("raw_").and_then(super::schema::table);
                        let Some(view) = super::schema::table(text).or_else(raw) else {
                            return Err(self.unknown_table(text, table.span));
                        };
                        if view == View::CohortPeople {
                            // Every use has all versions in it.
                            self.charge(self.shared.env.cohorts.len(), table.span)?;
                        }
                        let binding = Binding::Table(label, Box::new(TableUse::new(view, name)));
                        (Source::With(name, name), binding)
                    }
                }
            }
        };
        self.scope().bindings.push(binding);
        Ok(source)
    }

    fn unknown_table(&self, name: &str, span: Span) -> Error {
        let error = Error::new(format!("There is no table `{name}`."), span);
        if name.starts_with("system.") {
            return error.suggest(
                "PostHog has its own objects there, such as flags. Here only the API has them.",
            );
        }
        let withs = self.withs.iter().map(|with| with.label.as_str());
        let bindings = self
            .scopes
            .last()
            .into_iter()
            .flat_map(|scope| &scope.bindings);
        let known = TABLES.iter().map(|(name, ..)| *name).chain(withs);
        match super::error::closest(name, known.chain(bindings.filter_map(Binding::alias))) {
            Some(close) => error.suggest(format!("Did you mean `{close}`?")),
            None => {
                let names = TABLES.map(|(name, ..)| format!("`{name}`"));
                error.suggest(format!("There are {}.", names.join(", ")))
            }
        }
    }

    fn join(&mut self, join: &ast::Join) -> Result<(&'static str, Option<Sql>)> {
        use ast::JoinKind;
        let kind = match join.kind {
            JoinKind::Inner => "INNER",
            JoinKind::Left => "LEFT",
            JoinKind::Right => "RIGHT",
            JoinKind::Full => "FULL",
            JoinKind::Cross => "CROSS",
            JoinKind::LeftAny => "LEFT ANY",
            JoinKind::InnerAny => "INNER ANY",
            JoinKind::LeftSemi => "LEFT SEMI",
            JoinKind::LeftAnti => "LEFT ANTI",
            JoinKind::LeftAsof => "ASOF LEFT",
            JoinKind::InnerAsof => "ASOF",
        };
        let on = match &join.on {
            None => None,
            Some(ast::JoinOn::Expr(on)) => {
                self.scope().in_join = true;
                let on = self.without_aggregates("ON", |this| this.expr(on));
                self.scope().in_join = false;
                Some(on?.sql)
            }
            Some(ast::JoinOn::Using(names)) => {
                let mut pairs = Vec::new();
                let last = self.scope().bindings.len() - 1;
                for name in names {
                    let path = [Key::Name(name.clone())];
                    let span = join.table.span;
                    let left = (0..last).find(|&index| self.binding_has(index, name));
                    let left = self.table_column(left.unwrap_or(0), &path, span)?;
                    let right = self.table_column(last, &path, span)?;
                    pairs.push(infix("=", left.sql, right.sql));
                    self.scope().shared.insert(name.clone());
                }
                sql::all(pairs)
            }
        };
        Ok((kind, on))
    }

    /// Passes limits on the time of events to the sessions joined to them, which are
    /// made from all events otherwise.
    fn limit_reading(&mut self, filter: &Sql) {
        for binding in &mut self.scope().bindings {
            if let Binding::Table(_, table) = binding {
                let mut bounds = Vec::new();
                for column in table.time_columns() {
                    time_bounds(filter, &column, &mut bounds);
                }
                table.limit_time(&bounds);
                if let Some(ids) = table
                    .event_column_name()
                    .and_then(|column| only_list(filter, &column))
                {
                    table.limit_to(Only::Events(ids), &[]);
                    continue;
                }
                let person = table.person_column_name();
                if let Some(person) = person.and_then(|column| only_value(filter, &column)) {
                    table.limit_to(Only::Person(person), &bounds);
                    continue;
                }
                for (key, column) in table.group_column_names() {
                    if let Some(group) = only_value(filter, &column) {
                        table.limit_to(Only::Group(key, group), &bounds);
                    }
                }
            }
        }
    }

    // Names

    fn binding_has(&self, index: usize, name: &str) -> bool {
        let scope = self.scopes.last();
        match scope.and_then(|scope| scope.bindings.get(index)) {
            Some(Binding::Table(_, table)) => table.has(name, self.shared.env),
            Some(Binding::Query(_, _, columns)) => columns.by_label.contains_key(name),
            None => false,
        }
    }

    fn table_column(&mut self, index: usize, path: &[Key], span: Span) -> Result<Typed> {
        let last = self.scopes.len().saturating_sub(1);
        let binding = self
            .scopes
            .get_mut(last)
            .and_then(|scope| scope.bindings.get_mut(index));
        match (binding, path.split_first()) {
            (Some(Binding::Table(_, table)), Some(_)) => {
                let (sql, kind) = table.column(&mut self.shared, path, span)?;
                Ok(Typed::new(sql, kind))
            }
            (Some(Binding::Query(alias, name, columns)), Some((Key::Name(first), rest))) => {
                let Some(place) = columns.by_label.get(first) else {
                    let alias = alias.as_deref().unwrap_or("The subquery");
                    let message = format!("{alias} has no column `{first}`.");
                    let known = columns.list.iter().map(|column| column.label.as_str());
                    return Err(Error::new(message, span).did_you_mean(first, known));
                };
                let Some(column) = place.and_then(|index| columns.list.get(index)) else {
                    let message = format!("Two columns of the subquery are called `{first}`.");
                    return Err(Error::new(message, span).suggest("Rename one with `AS`."));
                };
                let value = Typed::new(Sql::Column(*name, column.name), column.kind);
                self.descend(value, rest, span)
            }
            _ => Err(Error::new("There is no table for this column.", span)),
        }
    }

    fn field(&mut self, chain: &[String], span: Span) -> Result<Typed> {
        let Some((first, rest)) = chain.split_first() else {
            return Err(Error::new("A field has no name.", span));
        };
        let keys = |names: &[String]| names.iter().cloned().map(Key::Name).collect::<Vec<_>>();
        let lambda = self.lambdas.iter().rev().find(|(name, _)| name == first);
        if let Some((_, name)) = lambda {
            let value = Typed::new(Sql::Name(*name), Type::UNKNOWN);
            return self.descend(value, &keys(rest), span);
        }
        let bindings = &self.scope().bindings;
        if !rest.is_empty() {
            let table = bindings
                .iter()
                .position(|binding| binding.alias() == Some(first));
            if let Some(index) = table {
                return self.table_column(index, &keys(rest), span);
            }
        }
        if let Some((name, kind)) = self.scope().aliases.get(first).copied() {
            let value = Typed::new(Sql::Name(name), kind);
            return self.descend(value, &keys(rest), span);
        }
        let count = self.scope().bindings.len();
        let mut with = (0..count).filter(|&index| self.binding_has(index, first));
        if let Some(index) = with.next() {
            let other = with.next();
            if other.is_some() && !self.scope().shared.contains(first) {
                let message = format!("`{first}` is a column of more than one table.");
                let names = self.scope().bindings.iter().filter_map(Binding::alias);
                let names = names
                    .map(|name| format!("`{name}.{first}`"))
                    .collect::<Vec<_>>();
                return Err(Error::new(message, span)
                    .suggest(format!("Write one of {}.", names.join(", "))));
            }
            return self.table_column(index, &keys(chain), span);
        }
        let position = self.withs.iter().rposition(|with| with.label == *first);
        if let Some(position) = position
            && let WithValue::Expr(expr) = &self.withs[position].value
        {
            let expr = expr.clone();
            // The value sees only names from before it, so it cannot use itself.
            let after = self.withs.split_off(position);
            let value = self.raw(&expr);
            self.withs.extend(after);
            return self.descend(value?, &keys(rest), span);
        }
        Err(self.unknown_field(first, span))
    }

    fn unknown_field(&self, name: &str, span: Span) -> Error {
        let error = Error::new(format!("There is no column `{name}`."), span);
        let outer = self.scopes.iter().rev().skip(1);
        let mut outer = outer.flat_map(|scope| &scope.bindings);
        if outer.any(|binding| binding.alias() == Some(name)) {
            return error
                .suggest("A subquery cannot use columns of the query around it: use a join.");
        }
        let Some(scope) = self.scopes.last() else {
            return error;
        };
        if let [Binding::Table(_, table)] = scope.bindings.as_slice()
            && (name == "team_id" || name.starts_with('$'))
        {
            // Says it better.
            let mut shared = Shared {
                env: self.shared.env,
                params: Values::default(),
                made: 0,
                labels: vec![],
                whole_json: false,
                finds_null: false,
                own_columns: false,
            };
            let mut table = TableUse::new(table.view, table.name);
            let path = [Key::Name(name.to_owned())];
            if let Err(error) = table.column(&mut shared, &path, span) {
                return error;
            }
        }
        if scope.bindings.is_empty() {
            return error.suggest("Add `FROM events`, or use single quotes for text.");
        }
        let instead = scope.bindings.iter().find_map(|binding| match binding {
            Binding::Table(_, table) => in_its_place(table.view, name),
            Binding::Query(..) => None,
        });
        if let Some(instead) = instead {
            return error.suggest(instead);
        }
        let mut known: Vec<&str> = scope.aliases.keys().map(String::as_str).collect();
        for binding in &scope.bindings {
            known.extend(binding.alias());
            match binding {
                Binding::Table(_, table) => known.extend(table.names(self.shared.env)),
                Binding::Query(_, _, columns) => {
                    known.extend(columns.list.iter().map(|column| column.label.as_str()));
                }
            }
        }
        // The same input must give the same message.
        known.sort_unstable();
        match super::error::closest(name, known) {
            Some(close) => error.suggest(format!("Did you mean `{close}`?")),
            None => error.suggest(format!("For a property, write `properties.{name}`.")),
        }
    }

    /// Follows the parts of a field after a value.
    fn descend(&mut self, value: Typed, path: &[Key], span: Span) -> Result<Typed> {
        let Some((first, rest)) = path.split_first() else {
            return Ok(value);
        };
        match (value.kind.base, first) {
            // A property that is itself JSON is text.
            (Base::Json | Base::String, _) => {
                let sql = json_value(&mut self.shared, value.sql, path);
                Ok(Typed::new(sql, Type::nullable(Base::String)))
            }
            (Base::Tuple | Base::Unknown, Key::Index(index)) if *index > 0 => {
                let sql = func("tupleElement", [value.sql, Sql::Int(*index)]);
                self.descend(Typed::new(sql, Type::UNKNOWN), rest, span)
            }
            (Base::Unknown, Key::Name(name)) => {
                let name = self.shared.text(name);
                let sql = func("tupleElement", [value.sql, name]);
                self.descend(Typed::new(sql, Type::UNKNOWN), rest, span)
            }
            (Base::Array, Key::Index(index)) => {
                let sql = func("arrayElement", [value.sql, Sql::Int(*index)]);
                self.descend(Typed::new(sql, Type::UNKNOWN), rest, span)
            }
            _ => {
                let message = format!("A value of type {} has no parts.", value.kind.name());
                Err(Error::new(message, span))
            }
        }
    }

    // Expressions

    fn deeper<T>(&mut self, span: Span, inner: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.charge(1, span)?;
        if self.depth >= MAX_DEPTH {
            return Err(too_large(span));
        }
        self.depth += 1;
        let result = inner(self);
        self.depth -= 1;
        result
    }

    /// Counts parts of the statement. Whatever can be there more often than it is
    /// written must be counted.
    fn charge(&mut self, nodes: usize, span: Span) -> Result<()> {
        self.nodes = self.nodes.saturating_add(nodes);
        match self.nodes > MAX_NODES {
            true => Err(too_large(span)),
            false => Ok(()),
        }
    }

    /// Compiles an expression that the statement has `count` times.
    fn repeated(&mut self, expr: &Expr, count: usize) -> Result<Vec<Operand>> {
        let before = self.nodes;
        let Operand {
            value,
            constant,
            span,
        } = self.operand(expr)?;
        let copies = count.saturating_sub(1);
        self.charge((self.nodes - before).saturating_mul(copies), span)?;
        let copy = |_| Operand {
            value: Typed::new(value.sql.clone(), value.kind),
            constant: constant.clone(),
            span,
        };
        Ok((0..count).map(copy).collect())
    }

    fn operand(&mut self, expr: &Expr) -> Result<Operand> {
        Ok(Operand {
            value: self.raw(expr)?,
            constant: text(expr),
            span: expr.span,
        })
    }

    fn without_aggregates<T>(
        &mut self,
        clause: &'static str,
        inner: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let before = std::mem::replace(&mut self.aggregates, Aggregates::Refused(clause));
        let result = inner(self);
        self.aggregates = before;
        result
    }

    /// An expression whose times are in the time zone of the team.
    fn expr(&mut self, expr: &Expr) -> Result<Typed> {
        let value = self.raw(expr)?;
        Ok(self.in_zone(value))
    }

    fn in_zone(&mut self, value: Typed) -> Typed {
        if value.kind.base != Base::UtcTime {
            return value;
        }
        let kind = Type {
            base: Base::Time,
            ..value.kind
        };
        if self.shared.env.timezone == chrono_tz::Tz::UTC {
            return Typed::new(value.sql, kind);
        }
        let zone = self.shared.timezone();
        Typed::new(func("toTimeZone", [value.sql, zone]), kind)
    }

    /// Like `expr`, but times may be in UTC. That is enough for comparing and
    /// grouping, and lets ClickHouse use its indexes.
    fn raw(&mut self, expr: &Expr) -> Result<Typed> {
        self.deeper(expr.span, |this| this.raw_inner(expr))
    }

    fn raw_inner(&mut self, expr: &Expr) -> Result<Typed> {
        let span = expr.span;
        match &expr.kind {
            ExprKind::Constant(constant) => Ok(self.constant(constant)),
            ExprKind::Field(chain) => self.field(chain, span),
            ExprKind::Index { base, index } => self.index(base, index, span),
            ExprKind::Access { base, key } => {
                let base = self.raw(base)?;
                let key = match key.parse() {
                    Ok(index) => Key::Index(index),
                    Err(_) => Key::Name(key.clone()),
                };
                self.descend(base, &[key], span)
            }
            ExprKind::Call(call) => self.call(call, span),
            ExprKind::Arithmetic { op, left, right } => {
                let (left_expr, right_expr) = (left, right);
                let mut left = self.expr(left)?;
                let mut right = self.expr(right)?;
                if right.kind.base == Base::Interval {
                    left = self.moved_time(left, left_expr)?;
                } else if left.kind.base == Base::Interval {
                    right = self.moved_time(right, right_expr)?;
                }
                Ok(arithmetic(*op, left, right))
            }
            ExprKind::Compare { op, left, right } => self.compare(*op, left, right),
            ExprKind::And(list) => self.logic("AND", list, true),
            ExprKind::Or(list) => self.logic("OR", list, false),
            ExprKind::Not(inner) => {
                let inner = self.condition(inner)?;
                let kind = Type {
                    base: Base::Bool,
                    ..inner.kind
                };
                Ok(Typed::new(func("not", [inner.sql]), kind))
            }
            ExprKind::Between {
                expr,
                low,
                high,
                negated,
            } => {
                let (first, second, joined) = match negated {
                    false => (CompareOp::GtEq, CompareOp::LtEq, "AND"),
                    true => (CompareOp::Lt, CompareOp::Gt, "OR"),
                };
                let mut value = self.repeated(expr, 2)?.into_iter();
                let mut half = |op, bound| {
                    let bound = self.operand(bound)?;
                    match value.next() {
                        Some(value) => self.compare_values(op, value, bound),
                        None => Err(too_large(span)),
                    }
                };
                let (low, high) = (half(first, low)?, half(second, high)?);
                let kind = Type::new(Base::Bool);
                Ok(Typed::new(infix(joined, low.sql, high.sql), kind))
            }
            ExprKind::Case {
                operand,
                branches,
                otherwise,
            } => {
                let mut args = Vec::new();
                let mut kinds = Vec::new();
                let operands = match operand {
                    Some(operand) => self.repeated(operand, branches.len())?,
                    None => vec![],
                };
                let mut operands = operands.into_iter();
                for (condition, result) in branches {
                    args.push(match operands.next() {
                        Some(operand) => {
                            let condition = self.operand(condition)?;
                            self.compare_values(CompareOp::Eq, operand, condition)?.sql
                        }
                        None => self.condition(condition)?.sql,
                    });
                    let result = self.expr(result)?;
                    kinds.push(result.kind);
                    args.push(result.sql);
                }
                let otherwise = match otherwise {
                    Some(otherwise) => self.expr(otherwise)?,
                    None => null(),
                };
                kinds.push(otherwise.kind);
                args.push(otherwise.sql);
                Ok(Typed::new(func("multiIf", args), common(&kinds)))
            }
            ExprKind::Cast { expr, to } => self.cast(expr, to, span),
            ExprKind::Interval { value, unit } => {
                let value = self.expr(value)?;
                let sql = func(interval_function(*unit), [value.sql]);
                Ok(Typed::new(sql, Type::new(Base::Interval)))
            }
            ExprKind::Tuple(items) => {
                let items = self.list(items)?;
                let sql = Sql::Tuple(items.into_iter().map(|item| item.sql).collect());
                Ok(Typed::new(sql, Type::new(Base::Tuple)))
            }
            ExprKind::Array(items) => {
                let items = self.list(items)?;
                let sql = Sql::Array(items.into_iter().map(|item| item.sql).collect());
                Ok(Typed::new(sql, Type::new(Base::Array)))
            }
            ExprKind::Lambda { .. } => Err(Error::new(
                "A lambda works only as an argument of a function.",
                span,
            )
            .suggest("Such as `arrayMap(x -> x + 1, array)`.")),
            ExprKind::Subquery(query) => {
                let (statement, outputs) = self.subquery(query)?;
                let kind = match outputs.as_slice() {
                    [only] => Type::nullable(only.kind.base),
                    _ => Type::UNKNOWN,
                };
                Ok(Typed::new(statement, kind))
            }
            ExprKind::Asterisk { .. } => Err(Error::new(
                "`*` works only after `SELECT` and in `count(*)`.",
                span,
            )),
            ExprKind::Placeholder(path) => {
                let names: Vec<&str> = path.iter().map(String::as_str).collect();
                match (names.as_slice(), &self.options.filters) {
                    (["filters"], Some(filters)) => self.filters(filters, &filters.dates, span),
                    (["filters", "previous"], Some(filters)) => {
                        self.filters(filters, previous(filters, span)?, span)
                    }
                    _ => {
                        let path = path.join(".");
                        let message = format!("Nothing is given for `{{{path}}}`.");
                        Err(Error::new(message, span))
                    }
                }
            }
        }
    }

    /// `{filters}`: the date range and property filters for the table of this query.
    fn filters(&mut self, filters: &Filters, dates: &DateRange, span: Span) -> Result<Typed> {
        let (alias, view, scope, time) = self.filtered_table(span)?;
        let env = self.shared.env;
        let rules = Rules::new(env, self.options.now);
        let condition = filters.condition(dates, scope, time, &rules);
        self.made_condition(condition, view, &alias, span)
    }

    /// `{filters(joined AS timestamp, plan AS 'plan')}`: the same for expressions of the
    /// query, so there need not be a table that the filters know.
    fn bound_filters(&mut self, call: &ast::Call, span: Span) -> Result<Typed> {
        let Some(filters) = &self.options.filters else {
            let message = format!("Nothing is given for `{}`.", call.name);
            return Err(Error::new(message, span));
        };
        let dates = match call.name.as_str() {
            "{filters.previous}" => previous(filters, span)?,
            _ => &filters.dates,
        };
        let (pairs, _) = call.args.as_chunks::<2>();
        // Every value of every filter can have a copy of its expression. Names of columns are
        // small, and counted when they are compiled.
        let mut size = 0_usize;
        for [_, value] in pairs {
            value.clone().visit_mut(&mut |_| {
                size += 1;
                Ok(())
            })?;
        }
        let more = size.saturating_sub(pairs.len());
        self.charge(more.saturating_mul(filters.size()), span)?;
        let rules = Rules::new(self.shared.env, self.options.now);
        let condition = filters.bound(dates, pairs, &rules);
        let mut condition = condition.map_err(|mut error| {
            error.span = span;
            error
        })?;
        // What the author wrote keeps its place.
        condition.visit_mut(&mut |expr| {
            if expr.span.end == 0 {
                expr.span = span;
            }
            Ok(())
        })?;
        self.raw(&condition)
    }

    /// `channelType(source, medium, campaign, domain, url, gclid, fbclid, gad_source)`
    /// for insights that make sessions themselves.
    fn channel(&mut self, args: &[Expr], span: Span) -> Result<Typed> {
        let args = args.iter().map(|arg| Ok(self.raw(arg)?.sql));
        let args: Vec<Sql> = args.collect::<Result<_>>()?;
        let Ok(
            [
                source,
                medium,
                campaign,
                domain,
                url,
                gclid,
                fbclid,
                gad_source,
            ],
        ) = <[Sql; 8]>::try_from(args)
        else {
            return Err(Error::new("`channelType` needs 8 values.", span));
        };
        let entry = Entry {
            source,
            medium,
            campaign,
            domain,
            url,
            gclid,
            fbclid,
            gad_source,
        };
        let channel = channel_type(&mut self.shared, entry);
        Ok(Typed::new(channel, Type::new(Base::String)))
    }

    /// `sessionStartOfPeriods(first, last, first, last)` for web analytics: see
    /// [`TableUse::period_start`].
    fn period_start(&mut self, args: &[Expr], span: Span) -> Result<Typed> {
        let args = args.iter().map(|arg| Ok(self.raw(arg)?.sql));
        let args: Vec<Sql> = args.collect::<Result<_>>()?;
        let (periods, rest) = args.as_chunks::<2>();
        if periods.is_empty() || !rest.is_empty() {
            let message = "`sessionStartOfPeriods` needs two times for each period.";
            return Err(Error::new(message, span));
        }
        if !args.iter().all(Sql::is_constant) {
            let message = "The times of `sessionStartOfPeriods` cannot depend on a row.";
            return Err(Error::new(message, span));
        }
        let periods = periods.iter().cloned().map(<(Sql, Sql)>::from).collect();
        let scope = self.scopes.last_mut();
        match scope.and_then(|scope| scope.bindings.first_mut()) {
            Some(Binding::Table(_, table)) if table.view == View::Events => {
                let (sql, kind) = table.period_start(&mut self.shared, periods, span)?;
                Ok(Typed::new(sql, kind))
            }
            _ => Err(Error::new(
                "`sessionStartOfPeriods` needs `FROM events`.",
                span,
            )),
        }
    }

    /// `matchesAction('Signed up')`, also with the id of the action.
    fn matches_action(&mut self, args: &[Expr], span: Span) -> Result<Typed> {
        let env = self.shared.env;
        let found = match args.iter().map(text).collect::<Vec<_>>().as_slice() {
            [Some(Constant::Int(id))] => env.actions.iter().find(|action| action.id == *id),
            [Some(Constant::String(name))] => {
                env.actions.iter().find(|action| action.name == *name)
            }
            _ => {
                let message = "`matchesAction` needs the name or the id of an action.";
                return Err(Error::new(message, span));
            }
        };
        let action = found.ok_or_else(|| Error::new("There is no such action.", span))?;
        let (alias, view, ..) = self.filtered_table(span)?;
        if view != View::Events {
            return Err(Error::new("`matchesAction` needs `FROM events`.", span));
        }
        let rules = Rules::new(env, self.options.now);
        let condition = crate::actions::steps(&crate::actions::read(action), &rules);
        self.made_condition(condition, view, &alias, span)
    }

    /// The table that made conditions are about, with its kind of rows and their time.
    fn filtered_table(&mut self, span: Span) -> Result<(String, View, FilterScope, &'static str)> {
        let bindings = &self.scope().bindings;
        let tables = bindings.iter().filter_map(|binding| match binding {
            Binding::Table(Some(alias), table) => {
                let (scope, time) = match table.view {
                    View::Events => (FilterScope::Event, "timestamp"),
                    View::Persons => (FilterScope::Person, "created_at"),
                    View::Groups(_) => (FilterScope::Group, "created_at"),
                    View::Sessions => (FilterScope::Session, "$start_timestamp"),
                    View::Replays => (FilterScope::Session, "start_time"),
                    View::CohortPeople | View::Logs | View::Spans => return None,
                };
                Some((alias.clone(), table.view, scope, time))
            }
            _ => None,
        });
        // Events first, since most filters are about them.
        let table = tables.min_by_key(|(_, view, ..)| *view != View::Events);
        table.ok_or_else(|| {
            Error::new("There is no table to filter.", span)
                .suggest("Use it in the query that has `FROM events`.")
        })
    }

    /// Compiles a condition that was made for one table.
    fn made_condition(
        &mut self,
        condition: Result<Expr>,
        view: View,
        alias: &str,
        span: Span,
    ) -> Result<Typed> {
        let mut condition = condition.map_err(|mut error| {
            error.span = span;
            error
        })?;
        qualify(&mut condition, view, alias, self.shared.env);
        condition.visit_mut(&mut |expr| {
            expr.span = span;
            Ok(())
        })?;
        self.raw(&condition)
    }

    fn subquery(&mut self, query: &ast::Query) -> Result<(Sql, Vec<Output>)> {
        // A subquery has its own `NULL` rules, also in the condition of a join.
        let (statement, outputs) = self.query(query, true)?;
        Ok((Sql::Query(Box::new(statement)), outputs))
    }

    fn list(&mut self, items: &[Expr]) -> Result<Vec<Typed>> {
        items.iter().map(|item| self.expr(item)).collect()
    }

    fn constant(&mut self, constant: &Constant) -> Typed {
        let mut param = |kind, text| self.shared.params.add(kind, ParamValue::Text(text));
        match constant {
            Constant::Null => null(),
            Constant::Bool(value) => Typed::new(Sql::Bool(*value), Type::new(Base::Bool)),
            Constant::Int(value) => Typed::new(Sql::Int(*value), Type::new(Base::Int)),
            Constant::Float(value) if value.is_finite() => {
                Typed::new(Sql::Float(*value), Type::new(Base::Float))
            }
            Constant::Float(value) => {
                let sql = param("Float64", value.to_string().to_lowercase());
                Typed::new(sql, Type::new(Base::Float))
            }
            Constant::String(text) => {
                Typed::new(param("String", text.clone()), Type::new(Base::String))
            }
            Constant::DateTime(time) => {
                let text = time.format("%Y-%m-%d %H:%M:%S%.6f").to_string();
                Typed::new(
                    param("DateTime64(6, 'UTC')", text),
                    Type::new(Base::UtcTime),
                )
            }
            Constant::Date(date) => {
                Typed::new(param("Date32", date.to_string()), Type::new(Base::Date))
            }
            Constant::Uuid(id) => Typed::new(param("UUID", id.to_string()), Type::new(Base::Uuid)),
        }
    }

    fn index(&mut self, base: &Expr, index: &Expr, span: Span) -> Result<Typed> {
        let key = match &index.kind {
            ExprKind::Constant(Constant::String(name)) => Some(Key::Name(name.clone())),
            ExprKind::Constant(Constant::Int(index)) => Some(Key::Index(*index)),
            _ => None,
        };
        // `properties['a']` is `properties.a`, and is read inside the table. So are the
        // attributes of logs and spans, where a missing one is NULL and not an empty text.
        let mut path = Vec::new();
        let mut inner = base;
        let mut keys: Vec<Key> = key.iter().cloned().collect();
        while let ExprKind::Index { base, index } = &inner.kind {
            match &index.kind {
                ExprKind::Constant(Constant::String(name)) => keys.push(Key::Name(name.clone())),
                ExprKind::Constant(Constant::Int(index)) => keys.push(Key::Index(*index)),
                _ => break,
            }
            inner = base;
        }
        if let (Some(_), ExprKind::Field(chain)) = (&key, &inner.kind)
            && let Some(table) = self.keyed_table(chain)
        {
            path.extend(chain[table.1..].iter().cloned().map(Key::Name));
            path.extend(keys.into_iter().rev());
            return self.table_column(table.0, &path, inner.span);
        }
        let base = self.expr(base)?;
        match (base.kind.base, key) {
            (Base::Json | Base::String, Some(key)) => self.descend(base, &[key], span),
            (Base::Json | Base::String, None) => {
                let key = Key::Value(self.expr(index)?.sql);
                self.descend(base, &[key], span)
            }
            (_, Some(Key::Name(_)) | None) | (Base::Array | Base::Unknown, _) => {
                let index = self.expr(index)?;
                let sql = func("arrayElement", [base.sql, index.sql]);
                Ok(Typed::new(sql, Type::UNKNOWN))
            }
            (_, Some(key)) => self.descend(base, &[key], span),
        }
    }

    /// If the field is inside a JSON column of a table, or is the attributes of a log or
    /// span: the table, and where the column begins in the chain.
    fn keyed_table(&mut self, chain: &[String]) -> Option<(usize, usize)> {
        let hidden = |name: &str| {
            self.lambdas.iter().any(|(other, _)| other == name)
                || self
                    .scopes
                    .last()
                    .is_some_and(|scope| scope.aliases.contains_key(name))
        };
        let scope = self.scopes.last()?;
        let mut tables = scope.bindings.iter().enumerate();
        let named = tables.find(|(_, binding)| {
            chain.len() > 1 && binding.alias() == chain.first().map(String::as_str)
        });
        let (index, start) = match named {
            Some((index, _)) => (index, 1),
            None if hidden(chain.first()?) => return None,
            None => {
                let first = chain.first()?;
                let mut with = (0..scope.bindings.len()).filter(|&at| self.binding_has(at, first));
                let index = with.next()?;
                if with.next().is_some() {
                    return None;
                }
                (index, 0)
            }
        };
        let Some(Binding::Table(_, table)) = scope.bindings.get(index) else {
            return None;
        };
        let column = &chain[start..];
        let keyed = match table.view {
            View::Logs | View::Spans => {
                matches!(column, [name] if name == "attributes" || name == "resource_attributes")
            }
            _ => column.iter().any(|name| name == "properties"),
        };
        keyed.then_some((index, start))
    }

    /// An attribute of a log or span as it is stored, where a missing one is empty, if
    /// `WHERE` looks for these texts. The rows are the same, since none of the texts is
    /// empty, and ClickHouse can use the index of the values.
    fn stored_attribute(&mut self, expr: &Expr, texts: &[Expr]) -> Result<Option<Typed>> {
        let looked_for =
            |one: &Expr| matches!(text(one), Some(Constant::String(text)) if !text.is_empty());
        let in_where = self.aggregates == Aggregates::Refused("WHERE");
        if !in_where || self.scope().in_join || !texts.iter().all(looked_for) {
            return Ok(None);
        }
        let (chain, key) = match &expr.kind {
            ExprKind::Field(chain) => match chain.split_last() {
                Some((key, chain)) => (chain, key),
                None => return Ok(None),
            },
            ExprKind::Index { base, index } => match (&base.kind, &index.kind) {
                (ExprKind::Field(chain), ExprKind::Constant(Constant::String(key))) => {
                    (chain.as_slice(), key)
                }
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        // These names come before those of columns.
        let hidden = |name: &String| {
            let mut bindings = self
                .scopes
                .last()
                .into_iter()
                .flat_map(|scope| &scope.bindings);
            self.lambdas.iter().any(|(other, _)| other == name)
                || chain.len() == 1 && bindings.any(|binding| binding.alias() == Some(name))
        };
        if chain.first().is_none_or(hidden) {
            return Ok(None);
        }
        let Some((index, start)) = self.keyed_table(chain) else {
            return Ok(None);
        };
        let scope = self.scopes.last_mut();
        match scope.and_then(|scope| scope.bindings.get_mut(index)) {
            Some(Binding::Table(_, table)) if matches!(table.view, View::Logs | View::Spans) => {
                let path = [&chain[start], key].map(|name| Key::Name(name.clone()));
                let value = table.stored_attribute(&mut self.shared, &path, expr.span)?;
                Ok(Some(Typed::new(value, Type::new(Base::String))))
            }
            _ => Ok(None),
        }
    }

    /// Something that is true or false. Text such as `'true'` is not.
    fn condition(&mut self, expr: &Expr) -> Result<Typed> {
        let value = self.expr(expr)?;
        if matches!(
            value.kind.base,
            Base::String
                | Base::Json
                | Base::Uuid
                | Base::Time
                | Base::Date
                | Base::Array
                | Base::Tuple
                | Base::Interval
        ) {
            let kind = value.kind.name();
            let article = if kind.starts_with(['A', 'I']) {
                "an"
            } else {
                "a"
            };
            let message = format!("This is {article} {kind}, not a condition.");
            return Err(Error::new(message, expr.span)
                .suggest("Compare it with something, such as `= 'true'`."));
        }
        Ok(value)
    }

    fn logic(&mut self, operator: &'static str, list: &[Expr], empty: bool) -> Result<Typed> {
        let mut parts = Vec::new();
        let mut nullable = false;
        for part in list {
            let part = self.condition(part)?;
            nullable |= part.kind.nullable;
            parts.push(part.sql);
        }
        let sql = match parts.len() {
            0 => Sql::Bool(empty),
            1 => parts.remove(0),
            _ => Sql::Infix(operator, parts),
        };
        let base = Base::Bool;
        Ok(Typed::new(sql, Type { base, nullable }))
    }

    fn cast(&mut self, expr: &Expr, to: &str, span: Span) -> Result<Typed> {
        let name = match to.to_ascii_lowercase().as_str() {
            "int" | "integer" | "bigint" | "smallint" | "int64" | "int32" => "toInt",
            "float" | "float64" | "double" | "real" | "numeric" | "decimal" => "toFloat",
            "string" | "text" | "varchar" | "char" => "toString",
            "bool" | "boolean" => "toBool",
            "date" => "toDate",
            "datetime" | "timestamp" | "timestamptz" | "datetime64" => "toDateTime",
            "uuid" => "toUUID",
            other => {
                let known = ["int", "float", "string", "bool", "date", "datetime", "uuid"];
                return Err(Error::new(format!("There is no type `{to}`."), span)
                    .did_you_mean(other, known));
            }
        };
        let call = ast::Call {
            name: name.to_owned(),
            args: vec![expr.clone()],
            ..ast::Call::default()
        };
        self.call(&call, span)
    }

    // Comparing

    fn compare(&mut self, op: CompareOp, left: &Expr, right: &Expr) -> Result<Typed> {
        match op {
            CompareOp::In | CompareOp::NotIn => self.is_in(op, left, right),
            CompareOp::InCohort | CompareOp::NotInCohort => self.in_cohort(op, left, right),
            _ => {
                let stored = match op {
                    CompareOp::Eq => self.stored_attribute(left, std::slice::from_ref(right))?,
                    _ => None,
                };
                let left = match stored {
                    Some(value) => Operand {
                        value,
                        constant: None,
                        span: left.span,
                    },
                    None => self.operand(left)?,
                };
                let right = self.operand(right)?;
                self.compare_values(op, left, right)
            }
        }
    }

    fn compare_values(&mut self, op: CompareOp, left: Operand, right: Operand) -> Result<Typed> {
        // `x = NULL` asks whether x is NULL, as in PostHog.
        let is_null = |side: &Operand| side.constant == Some(Constant::Null);
        if matches!(op, CompareOp::Eq | CompareOp::NotEq) && (is_null(&left) || is_null(&right)) {
            let side = if is_null(&right) { left } else { right };
            let name = if op == CompareOp::Eq {
                "isNull"
            } else {
                "isNotNull"
            };
            let sql = func(name, [side.value.sql]);
            return Ok(Typed::new(sql, Type::new(Base::Bool)));
        }
        let (left_span, right_span) = (left.span, right.span);
        let (left_constant, right_constant) = (left.constant, right.constant);
        let (mut left, mut right) = (left.value, right.value);
        if is_pattern(op) {
            left = as_text(left);
            right = as_text(right);
        } else {
            let ordered = !matches!(op, CompareOp::Eq | CompareOp::NotEq);
            match (left_constant, right_constant) {
                (None, Some(constant)) => {
                    right = self.constant_like(&mut left, &constant, ordered, right_span)?;
                }
                (Some(constant), None) => {
                    left = self.constant_like(&mut right, &constant, ordered, left_span)?;
                }
                _ => match (left.kind.base, right.kind.base) {
                    // The numbers and texts of properties, by PostHog's rules.
                    (Base::String, Base::Int | Base::Float) => {
                        number_with_text(&mut left, &mut right, ordered)
                    }
                    (Base::Int | Base::Float, Base::String) => {
                        number_with_text(&mut right, &mut left, ordered)
                    }
                    (Base::String, Base::Bool) => right = as_text(right),
                    (Base::Bool, Base::String) => left = as_text(left),
                    (Base::String, Base::Uuid) => right = as_text(right),
                    (Base::Uuid, Base::String) => left = as_text(left),
                    (Base::String, Base::UtcTime | Base::Time | Base::Date) => {
                        left = self.parse_time(left)
                    }
                    (Base::UtcTime | Base::Time | Base::Date, Base::String) => {
                        right = self.parse_time(right)
                    }
                    _ => {}
                },
            }
        }
        if left.kind.base == Base::Tuple || right.kind.base == Base::Tuple {
            left = self.in_zone(left);
            right = self.in_zone(right);
        }
        Ok(self.compared(op, left, right))
    }

    /// Writes the comparison. The result is never NULL: a missing value is unequal to
    /// every other value, and equal to another missing value.
    fn compared(&mut self, op: CompareOp, left: Typed, right: Typed) -> Typed {
        let nullable = left.kind.nullable || right.kind.nullable;
        let nullable = nullable && !self.scope().in_join;
        // Both sides can be missing. Never use a side twice here: in nested
        // comparisons, the statement would double with every level.
        let both = nullable && !left.sql.is_constant() && !right.sql.is_constant();
        let (l, r) = (left.sql, right.sql);
        let kind = Type::new(Base::Bool);
        match op {
            CompareOp::Eq if both => return Typed::new(func("isNotDistinctFrom", [l, r]), kind),
            CompareOp::NotEq if both => return Typed::new(func("isDistinctFrom", [l, r]), kind),
            _ => {}
        }
        let sql = match op {
            CompareOp::Eq => infix("=", l, r),
            CompareOp::NotEq => infix("!=", l, r),
            CompareOp::Lt => infix("<", l, r),
            CompareOp::LtEq => infix("<=", l, r),
            CompareOp::Gt => infix(">", l, r),
            CompareOp::GtEq => infix(">=", l, r),
            CompareOp::Like => infix("LIKE", l, r),
            CompareOp::NotLike => infix("NOT LIKE", l, r),
            // `ILIKE` itself can take hours for long texts, and cannot be stopped then.
            CompareOp::ILike => infix("LIKE", lower(l), lower(r)),
            CompareOp::NotILike => infix("NOT LIKE", lower(l), lower(r)),
            CompareOp::Regex => func("match", [l, r]),
            CompareOp::NotRegex => func("not", [func("match", [l, r])]),
            CompareOp::IRegex => func("match", [l, ignore_case(r)]),
            CompareOp::NotIRegex => func("not", [func("match", [l, ignore_case(r)])]),
            CompareOp::In | CompareOp::InCohort => infix("IN", l, r),
            CompareOp::NotIn | CompareOp::NotInCohort => infix("NOT IN", l, r),
        };
        let sql = match nullable {
            true => func("ifNull", [sql, Sql::Bool(op.is_negative())]),
            false => sql,
        };
        Typed::new(sql, kind)
    }

    /// A text or number from the query, in the type of what it is compared with.
    /// `other` may have to change instead.
    fn constant_like(
        &mut self,
        other: &mut Typed,
        constant: &Constant,
        ordered: bool,
        span: Span,
    ) -> Result<Typed> {
        let typed = match (other.kind.base, constant) {
            (Base::UtcTime | Base::Time, Constant::String(text)) => {
                match parse_time(text, self.shared.env.timezone) {
                    Some(time) => Constant::DateTime(time),
                    // Dates in properties can be compared with anything.
                    None if other.kind.nullable && !ordered => {
                        *other = as_text(std::mem::replace(other, null()));
                        constant.clone()
                    }
                    None => {
                        let message = format!("`{}` is not a date or time.", short(text));
                        return Err(Error::new(message, span)
                            .suggest("Write it as `2024-12-31` or `2024-12-31 23:59:59`."));
                    }
                }
            }
            (Base::Date, Constant::String(text)) => match text.parse::<NaiveDate>() {
                Ok(date) => Constant::Date(date),
                Err(_) => match parse_time(text, self.shared.env.timezone) {
                    Some(time) => Constant::DateTime(time),
                    None => {
                        let message = format!("`{}` is not a date.", short(text));
                        return Err(Error::new(message, span).suggest("Write it as `2024-12-31`."));
                    }
                },
            },
            (Base::Uuid, Constant::String(text)) => match text.parse::<Uuid>() {
                Ok(id) => Constant::Uuid(id),
                Err(_) => {
                    let message = format!("`{}` is not an id.", short(text));
                    return Err(Error::new(message, span)
                        .suggest("Ids look like `01890a5d-ac96-774b-bcce-b302099a8057`."));
                }
            },
            (Base::Int | Base::Float, Constant::String(text)) => match text.trim().parse::<f64>() {
                Ok(number) if number.is_finite() => match text.trim().parse::<i64>() {
                    Ok(number) => Constant::Int(number),
                    Err(_) => Constant::Float(number),
                },
                _ => {
                    *other = as_text(std::mem::replace(other, null()));
                    constant.clone()
                }
            },
            (Base::Bool, Constant::String(text)) => match text.as_str() {
                "true" => Constant::Bool(true),
                "false" => Constant::Bool(false),
                _ => {
                    *other = as_text(std::mem::replace(other, null()));
                    constant.clone()
                }
            },
            // A text and a number: equal if they are written the same, but ordered
            // as numbers, since '9' comes after '10'.
            (Base::String, Constant::Int(_) | Constant::Float(_)) if ordered => {
                *other = as_number(std::mem::replace(other, null()));
                constant.clone()
            }
            (Base::String, Constant::Int(number)) => Constant::String(number.to_string()),
            (Base::String, Constant::Float(number)) => Constant::String(number.to_string()),
            (Base::String, Constant::Bool(value)) => Constant::String(value.to_string()),
            (Base::String, Constant::Uuid(id)) => Constant::String(id.to_string()),
            (Base::String, Constant::DateTime(_) | Constant::Date(_)) => {
                *other = self.parse_time(std::mem::replace(other, null()));
                constant.clone()
            }
            _ => constant.clone(),
        };
        Ok(self.constant(&typed))
    }

    /// Text to time.
    fn parse_time(&mut self, value: Typed) -> Typed {
        let zone = self.shared.timezone();
        let sql = func(
            "parseDateTime64BestEffortOrNull",
            [value.sql, Sql::Int(6), zone],
        );
        Typed::new(sql, Type::nullable(Base::Time))
    }

    fn is_in(&mut self, op: CompareOp, left: &Expr, right: &Expr) -> Result<Typed> {
        let items = match &right.kind {
            ExprKind::Tuple(items) | ExprKind::Array(items) => Some(items.as_slice()),
            // `x IN (1)`: the parentheses are not a list for the parser.
            ExprKind::Constant(_) => Some(std::slice::from_ref(right)),
            _ => None,
        };
        let tuple = matches!(left.kind, ExprKind::Tuple(_));
        let stored = match items {
            Some(items) if op == CompareOp::In => self.stored_attribute(left, items)?,
            _ => None,
        };
        let mut left = match stored {
            Some(stored) => stored,
            None => self.raw(left)?,
        };
        let constants = items.and_then(|items| {
            let constants = items.iter().map(|item| Some((text(item)?, item.span)));
            constants.collect::<Option<Vec<_>>>()
        });
        let list = match (constants, &right.kind) {
            (Some(constants), _) if !tuple => {
                if constants.is_empty() {
                    let none = op == CompareOp::NotIn;
                    return Ok(Typed::new(Sql::Bool(none), Type::new(Base::Bool)));
                }
                let mut values = Vec::new();
                for (constant, span) in constants {
                    if constant == Constant::Null {
                        return Err(Error::new("NULL cannot be in a list.", span)
                            .suggest("Add `OR x IS NULL`."));
                    }
                    let value = self.constant_like(&mut left, &constant, false, span)?;
                    values.push(value.sql);
                }
                self.constant_list(values)
            }
            (_, ExprKind::Subquery(query)) => self.subquery(query)?.0,
            (_, ExprKind::Field(chain)) => match self.with_query(chain) {
                Some(query) => query,
                None => self.expr(right)?.sql,
            },
            _ => {
                left = self.in_zone(left);
                self.expr(right)?.sql
            }
        };
        // Rows without a value are not in a list, and are in a subquery that has such rows.
        let kind = left.kind;
        if kind.nullable && items.is_none() {
            self.shared.finds_null = true;
        }
        let operator = if op == CompareOp::In { "IN" } else { "NOT IN" };
        let sql = infix(operator, left.sql, list);
        let sql = match kind.nullable && !self.scope().in_join {
            true => func("ifNull", [sql, Sql::Bool(op == CompareOp::NotIn)]),
            false => sql,
        };
        Ok(Typed::new(sql, Type::new(Base::Bool)))
    }

    /// `x IN name`, where the name is from `WITH`.
    fn with_query(&mut self, chain: &[String]) -> Option<Sql> {
        let [name] = chain else { return None };
        let with = self.withs.iter().rev().find(|with| with.label == *name)?;
        let WithValue::Query(query, outputs) = &with.value else {
            return None;
        };
        self.nodes += outputs.len();
        let table = Name::Fixed("w");
        let columns = outputs.iter().map(|output| {
            let column = Sql::Column(table, output.name);
            (column, output.name)
        });
        Some(Sql::Query(Box::new(sql::query(Select {
            columns: columns.collect(),
            from: Some(Source::With(*query, table)),
            ..Select::default()
        }))))
    }

    /// One parameter for all texts, since every parameter costs room.
    fn constant_list(&mut self, values: Vec<Sql>) -> Sql {
        let mut texts = Vec::new();
        let mut list = None;
        for value in &values {
            let Sql::Param(index) = value else { break };
            let Param { kind, value } = &self.shared.params.list[*index];
            let (ParamValue::Text(text), "String" | "UUID") = (value, *kind) else {
                break;
            };
            if *list.get_or_insert(*kind) != *kind {
                break;
            }
            texts.push(text.clone());
        }
        match list {
            Some(kind) if texts.len() == values.len() && values.len() > 1 => {
                let kind = match kind {
                    "UUID" => "Array(UUID)",
                    _ => "Array(String)",
                };
                self.shared.params.add(kind, ParamValue::List(texts))
            }
            _ => Sql::Tuple(values),
        }
    }

    fn in_cohort(&mut self, op: CompareOp, left: &Expr, right: &Expr) -> Result<Typed> {
        let span = right.span;
        let cohorts = &self.shared.env.cohorts;
        let found = match &right.kind {
            ExprKind::Constant(Constant::Int(id)) => cohorts.iter().find(|cohort| cohort.id == *id),
            ExprKind::Constant(Constant::String(name)) => {
                let mut same = cohorts.iter().filter(|cohort| cohort.name == *name);
                let first = same.next();
                if same.next().is_some() {
                    let message = format!("There are several cohorts called '{}'.", short(name));
                    return Err(Error::new(message, span).suggest("Use the id of the cohort."));
                }
                first
            }
            _ => {
                return Err(Error::new("A cohort needs an id or a name.", span)
                    .suggest("Write `person_id IN COHORT 1`."));
            }
        };
        let Some(cohort) = found else {
            return Err(Error::new(format!("There is no cohort {right}."), span));
        };
        let members = cohort_members(self.shared.env, cohort);
        let left_span = left.span;
        let left = self.raw(left)?;
        if !matches!(left.kind.base, Base::Uuid | Base::Unknown) {
            return Err(Error::new("Cohorts have persons as members.", left_span)
                .suggest("Write `person_id IN COHORT 1`."));
        }
        let members = Typed::new(Sql::Query(Box::new(members)), Type::new(Base::Uuid));
        Ok(self.compared(op, left, members))
    }

    // Functions

    fn window(&mut self, window: &ast::Window) -> Result<sql::Window> {
        let mut out = sql::Window::default();
        for by in &window.partition_by {
            out.partition_by.push(self.raw(by)?.sql);
        }
        for order in &window.order_by {
            out.order_by.push(sql::OrderBy {
                by: self.raw(&order.expr)?.sql,
                descending: order.descending,
                nulls_first: order.nulls_first,
            });
        }
        let bound = |bound: ast::FrameBound| match bound {
            ast::FrameBound::UnboundedPreceding => Bound::Fixed("UNBOUNDED PRECEDING"),
            ast::FrameBound::Preceding(rows) => Bound::Rows(rows, "PRECEDING"),
            ast::FrameBound::CurrentRow => Bound::Fixed("CURRENT ROW"),
            ast::FrameBound::Following(rows) => Bound::Rows(rows, "FOLLOWING"),
            ast::FrameBound::UnboundedFollowing => Bound::Fixed("UNBOUNDED FOLLOWING"),
        };
        out.frame = window.frame.as_ref().map(|frame| Frame {
            rows: frame.unit == ast::FrameUnit::Rows,
            start: bound(frame.start),
            end: frame.end.map(bound),
        });
        Ok(out)
    }

    /// ClickHouse's own message for these has no place.
    fn number_expected(&self, call: &ast::Call) -> Result<()> {
        let (at, instead) = match call.name.as_str() {
            name if name.starts_with("toInterval") => (0, "Write a number, such as `7`."),
            "toStartOfWeek" => (1, "Write `1` for weeks that begin on Monday, or nothing."),
            _ => return Ok(()),
        };
        let Some(arg) = call.args.get(at) else {
            return Ok(());
        };
        match text(arg) {
            Some(Constant::String(given)) if given.trim().parse::<f64>().is_err() => {
                Err(Error::new("This is not a number.", arg.span).suggest(instead))
            }
            _ => Ok(()),
        }
    }

    fn call(&mut self, call: &ast::Call, span: Span) -> Result<Typed> {
        self.number_expected(call)?;
        if call.name == "argMinMerge"
            && let Some(made) = macros::expand(call, span)?
        {
            return self.raw(&made);
        }
        let Some((function, combinators)) = functions::find(&call.name) else {
            if ["{filters}", "{filters.previous}"].contains(&call.name.as_str()) {
                return self.bound_filters(call, span);
            }
            if call.name.eq_ignore_ascii_case("matchesAction") {
                return self.matches_action(&call.args, span);
            }
            if call.name == "channelType" {
                return self.channel(&call.args, span);
            }
            if call.name == "sessionStartOfPeriods" {
                return self.period_start(&call.args, span);
            }
            if let Some(property) = bots::function(&call.name) {
                let [agent, ..] = call.args.as_slice() else {
                    let message = format!("`{}` needs a user agent.", call.name);
                    return Err(Error::new(message, span));
                };
                if call.args.len() > 2 {
                    let message = format!("`{}` takes 1 or 2 arguments.", call.name);
                    return Err(Error::new(message, span));
                }
                let agent = as_text(self.expr(agent)?).sql;
                let no_sdk = Sql::Text("");
                if let Some((sql, kind)) = bots::virtual_property(property, &agent, &no_sdk) {
                    return Ok(Typed::new(sql, kind));
                }
            }
            if let Some(made) = macros::expand(call, span)? {
                return self.raw(&made);
            }
            if functions::comes_later(&call.name) {
                let message = format!("`{}` is not supported yet.", call.name);
                return Err(Error::new(message, span));
            }
            let error = Error::new(
                format!("There is no function `{}`.", short(&call.name)),
                span,
            );
            let cast = format!("to{}", call.name);
            return Err(match functions::find(&cast) {
                Some((function, _)) => error.suggest(format!("Did you mean `{}`?", function.name)),
                None => {
                    let mut names: Vec<_> = functions::names().collect();
                    names.sort_unstable();
                    error.did_you_mean(&call.name, names)
                }
            });
        };
        let name = &call.name;
        let more: usize = combinators
            .iter()
            .filter_map(|ending| {
                functions::COMBINATORS
                    .iter()
                    .find(|(other, _)| other == ending)
            })
            .map(|(_, more)| more)
            .sum();
        // `count(*)`
        let star = matches!(
            call.args.as_slice(),
            [Expr {
                kind: ExprKind::Asterisk { .. },
                ..
            }]
        );
        let args: &[Expr] = if star && function.name == "count" {
            &[]
        } else {
            &call.args
        };
        // `uniqMerge(state)` has one argument for every function.
        let merge = combinators.contains(&"Merge");
        let min = if merge { 1 } else { function.min } + more;
        let max = if merge { 1 } else { function.max }.saturating_add(more);
        if args.len() < min || args.len() > max {
            let wanted = match (min, max) {
                (min, max) if min == max => min.to_string(),
                (min, usize::MAX) => format!("at least {min}"),
                (min, max) => format!("{min} to {max}"),
            };
            let message = format!("`{name}` takes {wanted} arguments, not {}.", args.len());
            return Err(Error::new(message, span));
        }
        let aggregate = function.kind == Kind::Aggregate;
        if !aggregate && (call.distinct || call.filter.is_some()) {
            let message = format!("`{name}` is not an aggregate function.");
            return Err(Error::new(message, span).suggest("Remove `DISTINCT` or `FILTER`."));
        }
        if !aggregate && call.params.is_some() {
            return Err(Error::new(
                format!("`{name}` has only one list of arguments."),
                span,
            ));
        }
        if function.kind == Kind::Window && call.over.is_none() {
            return Err(Error::new(format!("`{name}` needs a window."), span)
                .suggest(format!("Write `{name}(...) OVER (ORDER BY ...)`.")));
        }
        if !aggregate && function.kind != Kind::Window && call.over.is_some() {
            let message = format!("`{name}` cannot be used with `OVER`.");
            return Err(Error::new(message, span));
        }
        if function.kind == Kind::Special {
            return self.special(function.name, args, span);
        }
        let over = match &call.over {
            None => None,
            Some(ast::Over::Window(window)) => Some(sql::Over::Window(self.window(window)?)),
            Some(ast::Over::Named(label)) => {
                let known = self.scope().windows.get(label).copied();
                let name = known.ok_or_else(|| {
                    Error::new(format!("There is no window `{label}`."), span)
                        .suggest(format!("Add `WINDOW {label} AS (...)`."))
                })?;
                Some(sql::Over::Named(name))
            }
        };
        let before = self.aggregates;
        if aggregate && over.is_none() {
            if let Aggregates::Refused(place) = self.aggregates {
                let error = Error::new(format!("`{name}` cannot be used in {place}."), span);
                return Err(match place {
                    "WHERE" => error.suggest("Use `HAVING` for conditions on aggregates."),
                    _ => error,
                });
            }
            self.aggregates = Aggregates::Refused("another aggregate function");
        }
        if functions::zone_position(function.name).is_some() {
            // Only checks it.
            self.zone_argument(function.name, args)?;
        }
        let lowered = self.arguments(args);
        let filter = match &call.filter {
            Some(filter) => Some(self.condition(filter)?.sql),
            None => None,
        };
        self.aggregates = before;
        let mut lowered = lowered?;
        if function.numeric
            && let Some(first) = lowered.first_mut()
            && first.kind.base == Base::String
        {
            *first = as_number(std::mem::replace(first, null()));
        }
        let json = function.name.starts_with("JSON") || function.name.starts_with("simpleJSON");
        if json && let Some(first) = lowered.first_mut() {
            let lists = function.returns == functions::Returns::Type(Base::Array);
            *first = json_text(std::mem::replace(first, null()), lists);
        }
        let params = match &call.params {
            Some(params) => Some(self.function_params(params)?),
            None => None,
        };
        let kinds: Vec<Type> = lowered.iter().map(|arg| arg.kind).collect();
        let mut kind = function.returns.resolve(&kinds);
        if combinators.contains(&"State") {
            kind = Type::new(Base::State);
        } else if combinators
            .iter()
            .any(|ending| !["If", "Distinct"].contains(ending))
        {
            kind = Type::UNKNOWN;
        }
        let sql = Sql::Call(Box::new(sql::Function {
            name: FunctionName(function.name, combinators),
            params,
            distinct: call.distinct,
            args: lowered.into_iter().map(|arg| arg.sql).collect(),
            filter,
            over,
        }));
        Ok(Typed::new(sql, kind))
    }

    /// Settings of an aggregate function, such as 0.9 in `quantile(0.9)(x)`.
    fn function_params(&mut self, params: &[Expr]) -> Result<Vec<Sql>> {
        let mut out = Vec::new();
        for param in params {
            match &param.kind {
                ExprKind::Constant(constant) if *constant != Constant::Null => {
                    out.push(self.constant(constant).sql);
                }
                _ => {
                    return Err(Error::new("This must be a number or a text.", param.span));
                }
            }
        }
        Ok(out)
    }

    fn arguments(&mut self, args: &[Expr]) -> Result<Vec<Typed>> {
        let mut out = Vec::new();
        for arg in args {
            let ExprKind::Lambda { params, body } = &arg.kind else {
                out.push(self.expr(arg)?);
                continue;
            };
            let before = self.lambdas.len();
            let mut names = Vec::new();
            for param in params {
                let name = self.shared.name('x');
                self.shared.labels.push((name, param.clone()));
                self.lambdas.push((param.clone(), name));
                names.push(name);
            }
            let body = self.expr(body);
            self.lambdas.truncate(before);
            let sql = Sql::Lambda(names, Box::new(body?.sql));
            out.push(Typed::new(sql, Type::UNKNOWN));
        }
        Ok(out)
    }

    /// `convertCurrency('EUR', 'USD', amount, timestamp)`, with the rates of that day.
    /// Without a rate the result is 0, as in PostHog.
    fn convert_currency(
        &mut self,
        from: &Expr,
        to: &Expr,
        amount: &Expr,
        time: Option<&Expr>,
        span: Span,
    ) -> Result<Typed> {
        let mut amount = self.expr(amount)?;
        if amount.kind.base != Base::Int && amount.kind.base != Base::Float {
            amount = as_number(amount);
        }
        let mut code = |currency: &Expr| -> Result<Sql> {
            let currency = as_text(self.expr(currency)?).sql;
            Ok(func(
                "ifNull",
                [func("toString", [currency]), Sql::Text("")],
            ))
        };
        let (from, to) = (code(from)?, code(to)?);
        let day = match time {
            Some(time) => crate::hogql::build::call("toDate", [time.clone()]),
            None => crate::hogql::build::call("today", []),
        };
        let mut day = self.expr(&day).map_err(|mut error| {
            error.span = span;
            error
        })?;
        let date = |text| func("toDate", [Sql::Text(text)]);
        // The tables end there. Later days have the last rate.
        let last = self
            .shared
            .text(&app_core::schema::exchange_rates_until().to_string());
        day.sql = func("least", [day.sql, func("toDate", [last])]);
        day.sql = func("ifNull", [day.sql, date("1970-01-01")]);
        let rate = |currency: Sql| {
            let month = func("toYYYYMM", [day.sql.clone()]);
            let rates = |table| {
                let key = [currency.clone(), month.clone()];
                func(
                    "joinGet",
                    [&[Sql::Text(table), Sql::Text("rates")][..], &key].concat(),
                )
            };
            let is_new = infix(">", month.clone(), Sql::Int(LAST_OLD_RATES));
            let rates = [is_new, rates("new_exchange_rates"), rates("exchange_rates")];
            let rates = func("if", rates);
            func(
                "arrayElement",
                [rates, func("toDayOfMonth", [day.sql.clone()])],
            )
        };
        let is_same = func("equals", [from.clone(), to.clone()]);
        let own = func("nullIf", [rate(from), Sql::Int(0)]);
        let factor = func("ifNull", [infix("/", rate(to), own), Sql::Int(0)]);
        let factor = func("if", [is_same, Sql::Int(1), factor]);
        let kind = Type {
            base: Base::Float,
            nullable: amount.kind.nullable,
        };
        Ok(Typed::new(infix("*", amount.sql, factor), kind))
    }

    /// Functions that become something else than a call with the same name.
    fn special(&mut self, name: &'static str, args: &[Expr], span: Span) -> Result<Typed> {
        let comparison = match name {
            "equals" => Some(CompareOp::Eq),
            "notEquals" => Some(CompareOp::NotEq),
            "less" => Some(CompareOp::Lt),
            "lessOrEquals" => Some(CompareOp::LtEq),
            "greater" => Some(CompareOp::Gt),
            "greaterOrEquals" => Some(CompareOp::GtEq),
            "in" => Some(CompareOp::In),
            "notIn" => Some(CompareOp::NotIn),
            "ilike" => Some(CompareOp::ILike),
            "notILike" => Some(CompareOp::NotILike),
            _ => None,
        };
        if let (Some(op), [left, right]) = (comparison, args) {
            return self.compare(op, left, right);
        }
        match (name, args) {
            ("and", _) => return self.logic("AND", args, true),
            ("or", _) => return self.logic("OR", args, false),
            ("not", [inner]) => {
                let kind = ExprKind::Not(Box::new(inner.clone()));
                return self.raw(&Expr { kind, span });
            }
            ("isNull" | "isNotNull", [value]) => {
                let value = self.raw(value)?;
                return Ok(Typed::new(func(name, [value.sql]), Type::new(Base::Bool)));
            }
            ("convertCurrency", [from, to, amount, time @ ..]) => {
                return self.convert_currency(from, to, amount, time.first(), span);
            }
            ("date_part", [unit, time]) => return self.date_part(unit, time, span),
            ("dateAdd" | "dateSub", _) => return self.date_add(name == "dateAdd", args, span),
            ("toDate" | "toDateTime" | "toDateTime64" | "toUUID", [value, rest @ ..]) => {
                if let Some(constant) = self.known_value(name, value, rest)? {
                    return Ok(constant);
                }
            }
            _ => {}
        }
        let Some(function) = functions::get(name) else {
            return Err(Error::new(format!("There is no function `{name}`."), span));
        };
        // The names of types and time zones are checked here.
        let types = ["JSONExtract", "accurateCast", "accurateCastOrNull"].contains(&name);
        let type_name = match (types, args.last().and_then(text)) {
            (true, Some(Constant::String(text))) if functions::type_name(&text).is_some() => {
                functions::type_name(&text)
            }
            (true, _) => {
                let last = args.last().map_or(span, |arg| arg.span);
                return Err(
                    Error::new("The last argument must be the name of a type.", last)
                        .suggest("Such as `'String'`, `'Int64'` or `'Array(String)'`."),
                );
            }
            _ => None,
        };
        if name == "arrayReduce" {
            return self.array_reduce(args, span);
        }
        let zone = self.zone_argument(name, args)?;
        let args_given = args.len();
        let lowered = self.arguments(args)?;
        let kinds: Vec<Type> = lowered.iter().map(|arg| arg.kind).collect();
        let first = kinds.first().copied().unwrap_or(Type::UNKNOWN);
        let mut args: Vec<Sql> = lowered.into_iter().map(|arg| arg.sql).collect();
        let kind = function.returns.resolve(&kinds);
        let typed = |sql| Ok(Typed::new(sql, kind));
        let float = Sql::Text("Float64");
        let int = Sql::Text("Int64");
        if name == "now" || name == "now64" {
            let now = func("now64", [Sql::Int(6), zone]);
            return Ok(Typed::new(now, Type::new(Base::Time)));
        }
        if name == "today" || name == "yesterday" {
            let today = func("toDate", [func("now64", [Sql::Int(6), zone])]);
            let day = match name {
                "today" => today,
                _ => infix("-", today, Sql::Int(1)),
            };
            return Ok(Typed::new(day, Type::new(Base::Date)));
        }
        if name.contains("CaseInsensitive") {
            // ClickHouse's own functions can take hours for long texts, and cannot be
            // stopped then.
            let (lower, search) = match name {
                "positionCaseInsensitive" => ("lower", "position"),
                "positionCaseInsensitiveUTF8" => ("lowerUTF8", "positionUTF8"),
                "countSubstringsCaseInsensitive" => ("lower", "countSubstrings"),
                "countSubstringsCaseInsensitiveUTF8" => ("lowerUTF8", "countSubstrings"),
                "multiSearchAnyCaseInsensitive" => ("lower", "multiSearchAny"),
                "multiSearchAnyCaseInsensitiveUTF8" => ("lowerUTF8", "multiSearchAny"),
                "multiSearchFirstPositionCaseInsensitive" => ("lower", "multiSearchFirstPosition"),
                "multiSearchFirstIndexCaseInsensitive" => ("lower", "multiSearchFirstIndex"),
                "multiSearchAllPositionsCaseInsensitive" => ("lower", "multiSearchAllPositions"),
                _ => ("lower", "hasToken"),
            };
            let several = name.starts_with("multi");
            let args = args.into_iter().enumerate();
            let args = args.map(|(index, arg)| match (index, arg) {
                (1, Sql::Array(texts)) => {
                    Sql::Array(texts.into_iter().map(|text| func(lower, [text])).collect())
                }
                (1, texts) if several => {
                    let text = self.shared.name('x');
                    let one = func(lower, [Sql::Name(text)]);
                    func("arrayMap", [Sql::Lambda(vec![text], Box::new(one)), texts])
                }
                (0 | 1, arg) => func(lower, [arg]),
                (_, arg) => arg,
            });
            return typed(func(search, args.collect::<Vec<_>>()));
        }
        if name == "array" {
            return Ok(Typed::new(Sql::Array(args), Type::new(Base::Array)));
        }
        if name == "concat" {
            let parts = args.into_iter().zip(&kinds).map(|(arg, kind)| match kind {
                Type {
                    base: Base::String | Base::Json,
                    nullable: false,
                } => arg,
                Type {
                    base: Base::String, ..
                } => func("ifNull", [arg, Sql::Text("")]),
                Type {
                    nullable: false, ..
                } => func("toString", [arg]),
                _ => func("ifNull", [func("toString", [arg]), Sql::Text("")]),
            });
            let mut parts: Vec<Sql> = parts.collect();
            if parts.len() < 2 {
                parts.push(Sql::Text(""));
            }
            return Ok(Typed::new(func("concat", parts), Type::new(Base::String)));
        }
        match name {
            "if" | "multiIf" => {
                let mut results: Vec<Type> = kinds.iter().skip(1).step_by(2).copied().collect();
                if kinds.len() % 2 == 1 {
                    results.extend(kinds.last());
                } else {
                    return Err(Error::new(
                        format!("`{name}` has no value for other cases."),
                        span,
                    )
                    .suggest("Add one more argument."));
                }
                return Ok(Typed::new(func(name, args), common(&results)));
            }
            "coalesce" | "ifNull" => {
                let mut kind = common(&kinds);
                kind.nullable = kinds.iter().all(|kind| kind.nullable);
                return Ok(Typed::new(func(name, args), kind));
            }
            "nullIf" | "toNullable" => {
                return Ok(Typed::new(func(name, args), Type::nullable(first.base)));
            }
            "assumeNotNull" => {
                return Ok(Typed::new(func(name, args), Type::new(first.base)));
            }
            "JSONExtract" => {
                let type_name = type_name.unwrap_or_default();
                let lists = !type_name.starts_with("Nullable");
                args.pop();
                args.push(self.shared.text(&type_name));
                let json = Typed::new(args.remove(0), first);
                args.insert(0, json_text(json, lists).sql);
                return Ok(Typed::new(func(name, args), named_type(&type_name)));
            }
            "accurateCast" | "accurateCastOrNull" => {
                let mut kind = named_type(&type_name.unwrap_or_default());
                kind.nullable |= first.nullable || name == "accurateCastOrNull";
                return Ok(Typed::new(func(name, args), kind));
            }
            _ => {}
        }
        let mut args = args.into_iter();
        let value = args.next().unwrap_or(Sql::Null);
        let second = args.next();
        // Only one of these runs, once.
        let text_value = |value| match first.base {
            Base::String | Base::Json => value,
            _ => func("toString", [value]),
        };
        let cast = |value, to| func("accurateCastOrNull", [value, to]);
        let hex = |value, hash| func("lower", [func("hex", [func(hash, [text_value(value)])])]);
        match name {
            "toInt" => typed(cast(value, int)),
            "toFloat" => typed(cast(value, float)),
            "toBool" => typed(cast(value, Sql::Text("Bool"))),
            "toUUID" => typed(cast(value, Sql::Text("UUID"))),
            "toIntOrZero" | "toIntOrDefault" | "toFloatOrZero" | "toFloatOrDefault" => {
                let to = if name.starts_with("toInt") {
                    int
                } else {
                    float
                };
                let base = if name.starts_with("toInt") {
                    Base::Int
                } else {
                    Base::Float
                };
                let other = second.unwrap_or(Sql::Int(0));
                Ok(Typed::new(
                    func("ifNull", [cast(value, to), other]),
                    Type::new(base),
                ))
            }
            "toDecimal" => {
                let scale = second.unwrap_or(Sql::Int(0));
                let sql = func("toDecimal64OrNull", [text_value(value), scale]);
                Ok(Typed::new(sql, Type::nullable(Base::Float)))
            }
            "toString" => typed(text_value(value)),
            "sha1Hex" => typed(hex(value, "SHA1")),
            "md5Hex" => typed(hex(value, "MD5")),
            "sha256Hex" => typed(hex(value, "SHA256")),
            "toDate" => {
                let nullable = first.nullable || first.base == Base::String;
                let base = Base::Date;
                let function = if first.base == Base::String {
                    "toDateOrNull"
                } else {
                    "toDate"
                };
                Ok(Typed::new(func(function, [value]), Type { base, nullable }))
            }
            "toDateTime" | "toDateTime64" => {
                let base = Base::Time;
                if first.base == Base::String {
                    let parse = "parseDateTime64BestEffortOrNull";
                    return typed(func(parse, [value, Sql::Int(6), zone]));
                }
                // As in PostHog, `toDateTime` cuts off parts of a second.
                let sql = match name {
                    "toDateTime" => func("toDateTime", [value, zone]),
                    _ => func("toDateTime64", [value, Sql::Int(6), zone]),
                };
                let nullable = first.nullable;
                Ok(Typed::new(sql, Type { base, nullable }))
            }
            "parseDateTime" => {
                let format = second.unwrap_or(Sql::Null);
                typed(func("parseDateTimeOrNull", [value, format, zone]))
            }
            "parseDateTimeBestEffort" => {
                let parse = "parseDateTime64BestEffortOrNull";
                typed(func(parse, [text_value(value), Sql::Int(6), zone]))
            }
            "fromUnixTimestamp" => typed(func("toDateTime64", [value, Sql::Int(6), zone])),
            "toTimeZone" => {
                let nullable = first.nullable;
                let base = Base::Time;
                Ok(Typed::new(
                    func("toTimeZone", [value, zone]),
                    Type { base, nullable },
                ))
            }
            "toStartOfWeek" => {
                // 3 starts on Monday, 0 on Sunday.
                let mode = if self.shared.env.week_starts_monday {
                    3
                } else {
                    0
                };
                let mode = second.unwrap_or(Sql::Int(mode));
                let nullable = first.nullable;
                let base = Base::Date;
                let mut args = vec![value, mode];
                if args_given == 3 {
                    args.push(zone);
                }
                Ok(Typed::new(
                    func("toStartOfWeek", args),
                    Type { base, nullable },
                ))
            }
            "split_part" => {
                // Text that has fewer parts gives an empty text, as in Postgres.
                let text = func("ifNull", [text_value(value), Sql::Text("")]);
                let parts = func("splitByString", [second.unwrap_or(Sql::Null), text]);
                let part = args.next().unwrap_or(Sql::Null);
                let sql = func("arrayElement", [parts, part]);
                Ok(Typed::new(sql, Type::new(Base::String)))
            }
            "sortableSemver" => {
                // From PostHog. Text that is no version becomes `[NULL]`, which is
                // unequal to everything.
                let pattern =
                    r"^\s*v?((0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*))(?:[-+][^\s]*)?\s*$";
                let text = func("ifNull", [text_value(value), Sql::Text("")]);
                let version = func("extract", [text, Sql::Text(pattern)]);
                let version = func(
                    "coalesce",
                    [func("nullIf", [version, Sql::Text("")]), Sql::Text("_")],
                );
                let part = self.shared.name('x');
                let number = func("toInt64OrNull", [Sql::Name(part)]);
                let number = Sql::Lambda(vec![part], Box::new(number));
                let parts = func("splitByChar", [Sql::Text("."), version]);
                let sql = func("arrayMap", [number, parts]);
                Ok(Typed::new(sql, Type::nullable(Base::Array)))
            }
            _ => Err(Error::new(
                format!("`{name}` cannot be used like this."),
                span,
            )),
        }
    }

    /// `date_part('year', time)`
    fn date_part(&mut self, unit: &Expr, time: &Expr, span: Span) -> Result<Typed> {
        let name = match text(unit) {
            Some(Constant::String(unit)) => match unit.to_ascii_lowercase().as_str() {
                "year" => Some("toYear"),
                "quarter" => Some("toQuarter"),
                "month" => Some("toMonth"),
                "week" => Some("toISOWeek"),
                "day" => Some("toDayOfMonth"),
                "dow" => Some("toDayOfWeek"),
                "doy" => Some("toDayOfYear"),
                "hour" => Some("toHour"),
                "minute" => Some("toMinute"),
                "second" => Some("toSecond"),
                _ => None,
            },
            _ => None,
        };
        let name = name.ok_or_else(|| {
            Error::new("The first argument must be a part of a time.", unit.span)
                .suggest("Such as `date_part('month', timestamp)`.")
        })?;
        let call = ast::Call {
            name: name.to_owned(),
            args: vec![time.clone()],
            ..ast::Call::default()
        };
        self.call(&call, span)
    }

    /// `dateAdd(time, INTERVAL 1 DAY)` or `dateAdd('day', 1, time)`.
    fn date_add(&mut self, add: bool, args: &[Expr], span: Span) -> Result<Typed> {
        let (time, by) = match args {
            [unit, count, time] => {
                let unit = match text(unit) {
                    Some(Constant::String(unit)) => ast::IntervalUnit::parse(&unit),
                    _ => None,
                };
                let unit = unit.ok_or_else(|| {
                    Error::new("The first argument must be a unit of time.", span)
                        .suggest("Such as `dateAdd('day', 1, timestamp)`.")
                })?;
                let value = Box::new(count.clone());
                let kind = ExprKind::Interval { value, unit };
                (time.clone(), Expr { kind, span })
            }
            [time, by] => (time.clone(), by.clone()),
            _ => return Err(Error::new("A time and an interval are needed.", span)),
        };
        let op = match add {
            true => ArithmeticOp::Add,
            false => ArithmeticOp::Sub,
        };
        let (left, right) = (Box::new(time), Box::new(by));
        let kind = ExprKind::Arithmetic { op, left, right };
        self.raw(&Expr { kind, span })
    }

    /// `toDateTime('2024-01-01')` is worked out here, so that ClickHouse sees a
    /// constant.
    fn known_value(&mut self, name: &str, value: &Expr, rest: &[Expr]) -> Result<Option<Typed>> {
        let Some(Constant::String(text)) = text(value) else {
            return Ok(None);
        };
        let constant = match name {
            "toUUID" => text.parse().ok().map(Constant::Uuid),
            "toDate" => {
                let date = text.parse().ok();
                let time = || parse_time(&text, self.shared.env.timezone);
                let local = |time: DateTime<Utc>| {
                    time.with_timezone(&self.shared.env.timezone).date_naive()
                };
                date.or_else(|| time().map(local)).map(Constant::Date)
            }
            _ if rest.is_empty() => {
                parse_time(&text, self.shared.env.timezone).map(Constant::DateTime)
            }
            _ => None,
        };
        Ok(constant.map(|constant| self.constant(&constant)))
    }

    /// `'2024-01-31' - INTERVAL 7 DAY`: a constant that is a time is read as one, as in
    /// comparisons.
    fn moved_time(&mut self, value: Typed, expr: &Expr) -> Result<Typed> {
        if value.kind.base != Base::String {
            return Ok(value);
        }
        let error = Error::new("An interval can only be added to a time.", expr.span);
        let Some(Constant::String(text)) = text(expr) else {
            return Err(error.suggest("This is a text: put `toDateTime(...)` around it."));
        };
        match parse_time(&text, self.shared.env.timezone) {
            Some(time) => Ok(self.constant(&Constant::DateTime(time))),
            None => Err(error.suggest("Write a time such as `'2024-01-31 12:00:00'`.")),
        }
    }

    /// The time zone for functions that take one: their last argument, or the team's.
    fn zone_argument(&mut self, name: &str, args: &[Expr]) -> Result<Sql> {
        let arg = functions::zone_position(name).and_then(|position| args.get(position));
        let Some(arg) = arg else {
            return Ok(self.shared.timezone());
        };
        let zone = match text(arg) {
            Some(Constant::String(zone)) => zone.parse::<chrono_tz::Tz>().ok(),
            _ => None,
        };
        match zone {
            Some(zone) => Ok(self.shared.text(zone.name())),
            None => Err(Error::new("This is not a time zone.", arg.span)
                .suggest("Write a name such as `'Europe/Berlin'`.")),
        }
    }

    fn array_reduce(&mut self, args: &[Expr], span: Span) -> Result<Typed> {
        let name = args.first().and_then(text);
        let Some(Constant::String(name)) = name else {
            return Err(
                Error::new("The first argument must be the name of a function.", span)
                    .suggest("Such as `arrayReduce('sum', array)`."),
            );
        };
        // `quantile(0.5)` has parameters, which are numbers.
        let (function, params) = name.split_once('(').unwrap_or((&name, ""));
        let numbers = params.strip_suffix(')').unwrap_or(params);
        let numbers = numbers
            .split(',')
            .all(|n| n.is_empty() || n.trim().parse::<f64>().is_ok());
        let known = functions::find(function);
        let known = known.filter(|(function, _)| function.kind == Kind::Aggregate);
        let Some((found, combinators)) = known.filter(|_| numbers) else {
            let message = format!("There is no aggregate function `{}`.", short(&name));
            return Err(Error::new(message, args[0].span));
        };
        let mut full = found.name.to_owned();
        full.extend(combinators);
        if let Some(at) = name.find('(') {
            full.push_str(&name[at..]);
        }
        let mut lowered = vec![self.shared.text(&full)];
        lowered.extend(self.arguments(&args[1..])?.into_iter().map(|arg| arg.sql));
        Ok(Typed::new(func("arrayReduce", lowered), Type::UNKNOWN))
    }
}

/// Makes sure that the columns in a condition are those of one table.
pub(crate) fn qualify(condition: &mut Expr, view: View, alias: &str, env: &Environment) {
    let table = TableUse::new(view, Name::Fixed("f"));
    condition.qualify(alias, &|name| table.has(name, env));
}

fn null() -> Typed {
    Typed::new(Sql::Null, Type::UNKNOWN)
}

fn rows(count: u64) -> Sql {
    Sql::Int(i64::try_from(count).unwrap_or(i64::MAX))
}

/// The value of a constant.
fn text(expr: &Expr) -> Option<Constant> {
    match &expr.kind {
        ExprKind::Constant(constant) => Some(constant.clone()),
        _ => None,
    }
}

fn is_pattern(op: CompareOp) -> bool {
    matches!(
        op,
        CompareOp::Like
            | CompareOp::NotLike
            | CompareOp::ILike
            | CompareOp::NotILike
            | CompareOp::Regex
            | CompareOp::NotRegex
            | CompareOp::IRegex
            | CompareOp::NotIRegex
    )
}

fn lower(text: Sql) -> Sql {
    func("lowerUTF8", [text])
}

fn ignore_case(pattern: Sql) -> Sql {
    func("concat", [Sql::Text("(?i)"), pattern])
}

/// The last month in `migrations/clickhouse/0004_exchange_rates.tsv.gz`. The later ones have
/// a table of their own.
const LAST_OLD_RATES: i64 = 202_412;

fn as_text(value: Typed) -> Typed {
    if matches!(value.kind.base, Base::String | Base::Json | Base::Unknown) {
        return value;
    }
    let kind = Type {
        base: Base::String,
        ..value.kind
    };
    Typed::new(func("toString", [value.sql]), kind)
}

/// Text that is not a number becomes NULL.
fn as_number(value: Typed) -> Typed {
    let sql = func("accurateCastOrNull", [value.sql, Sql::Text("Float64")]);
    Typed::new(sql, Type::nullable(Base::Float))
}

fn number_with_text(text: &mut Typed, number: &mut Typed, ordered: bool) {
    match ordered {
        true => *text = as_number(std::mem::replace(text, null())),
        false => *number = as_text(std::mem::replace(number, null())),
    }
}

/// The first argument of a JSON function must be text. ClickHouse has no nullable
/// lists, so a missing text is empty for functions that return them.
fn json_text(value: Typed, lists: bool) -> Typed {
    let value = as_text(value);
    if !lists || !value.kind.nullable {
        return value;
    }
    let kind = Type::new(Base::String);
    Typed::new(func("ifNull", [value.sql, Sql::Text("")]), kind)
}

/// The type of a value that is one of these.
fn common(kinds: &[Type]) -> Type {
    let nullable = kinds.iter().any(|kind| kind.nullable);
    // NULL has no type of its own.
    let known = |kind: &&Type| kind.base != Base::Unknown;
    let mut bases = kinds.iter().filter(known).map(|kind| kind.base);
    let Some(first) = bases.next() else {
        return Type::UNKNOWN;
    };
    let base = bases.fold(first, |base, other| match (base, other) {
        (a, b) if a == b => a,
        (Base::Int, Base::Float) | (Base::Float, Base::Int) => Base::Float,
        _ => Base::Unknown,
    });
    let certain = kinds
        .iter()
        .all(|kind| kind.base != Base::Unknown || kind.nullable);
    match certain {
        true => Type { base, nullable },
        false => Type::UNKNOWN,
    }
}

/// For names from [`functions::type_name`].
fn named_type(name: &str) -> Type {
    let inner = name
        .strip_prefix("Nullable(")
        .and_then(|name| name.strip_suffix(')'));
    let base = match inner.unwrap_or(name) {
        "String" => Base::String,
        "Bool" => Base::Bool,
        "UUID" => Base::Uuid,
        "Date" | "Date32" => Base::Date,
        name if name.starts_with("Int") || name.starts_with("UInt") => Base::Int,
        name if name.starts_with("Float") => Base::Float,
        name if name.starts_with("Array") => Base::Array,
        name if name.starts_with("Tuple") => Base::Tuple,
        _ => Base::Unknown,
    };
    let nullable = inner.is_some() || base == Base::Unknown;
    Type { base, nullable }
}

fn arithmetic(op: ArithmeticOp, left: Typed, right: Typed) -> Typed {
    // `properties.price * 2`
    let number = |value: Typed| match value.kind.base {
        Base::String => as_number(value),
        _ => value,
    };
    let (left, right) = (number(left), number(right));
    let nullable = left.kind.nullable || right.kind.nullable;
    let base = match (op, left.kind.base, right.kind.base) {
        (ArithmeticOp::Div, ..) => Base::Float,
        (_, Base::Int, Base::Int) => Base::Int,
        (_, Base::Int | Base::Float, Base::Int | Base::Float) => Base::Float,
        (ArithmeticOp::Add | ArithmeticOp::Sub, Base::Time, Base::Interval | Base::Int) => {
            Base::Time
        }
        (ArithmeticOp::Add | ArithmeticOp::Sub, Base::Date, Base::Int) => Base::Date,
        _ => Base::Unknown,
    };
    let operator = match op {
        ArithmeticOp::Add => "+",
        ArithmeticOp::Sub => "-",
        ArithmeticOp::Mul => "*",
        ArithmeticOp::Div => "/",
        ArithmeticOp::Mod => "%",
    };
    let kind = match base {
        Base::Unknown => Type::UNKNOWN,
        _ => Type { base, nullable },
    };
    Typed::new(infix(operator, left.sql, right.sql), kind)
}

/// The dates of `{filters.previous}`.
fn previous(filters: &Filters, span: Span) -> Result<&DateRange> {
    filters.previous.as_ref().ok_or_else(|| {
        Error::new("There is no period before all time.", span).suggest("Choose a start date.")
    })
}

fn interval_function(unit: ast::IntervalUnit) -> &'static str {
    use ast::IntervalUnit;
    match unit {
        IntervalUnit::Second => "toIntervalSecond",
        IntervalUnit::Minute => "toIntervalMinute",
        IntervalUnit::Hour => "toIntervalHour",
        IntervalUnit::Day => "toIntervalDay",
        IntervalUnit::Week => "toIntervalWeek",
        IntervalUnit::Month => "toIntervalMonth",
        IntervalUnit::Quarter => "toIntervalQuarter",
        IntervalUnit::Year => "toIntervalYear",
    }
}

/// The constant that `column` must be equal to, from conditions that all rows must meet.
fn only_value(filter: &Sql, column: &Sql) -> Option<Sql> {
    let Sql::Infix(operator, args) = filter else {
        return None;
    };
    match (*operator, args.as_slice()) {
        ("AND", parts) => parts.iter().find_map(|part| only_value(part, column)),
        ("=", [left, right]) if left == column => right.is_constant().then(|| right.clone()),
        ("=", [left, right]) if right == column => left.is_constant().then(|| left.clone()),
        _ => None,
    }
}

/// The constant list that `column` must be in, from conditions that all rows must meet.
fn only_list(filter: &Sql, column: &Sql) -> Option<Sql> {
    match filter {
        Sql::Infix("AND", parts) => parts.iter().find_map(|part| only_list(part, column)),
        Sql::Infix("IN", args) => match args.as_slice() {
            [left, list @ (Sql::Param(_) | Sql::Tuple(_))] if left == column => {
                let is_fixed = match list {
                    Sql::Tuple(all) => all.iter().all(Sql::is_constant),
                    _ => true,
                };
                is_fixed.then(|| list.clone())
            }
            _ => None,
        },
        _ => None,
    }
}

/// Limits that `filter` puts on `column`, from conditions that all rows must meet.
fn time_bounds(filter: &Sql, column: &Sql, out: &mut Vec<(&'static str, Sql)>) {
    let Sql::Infix(operator, args) = filter else {
        return;
    };
    match (*operator, args.as_slice()) {
        ("AND", parts) => parts.iter().for_each(|part| time_bounds(part, column, out)),
        (operator @ (">" | ">=" | "<" | "<="), [left, right]) => {
            if left == column && right.is_constant() {
                out.push((operator, right.clone()));
            } else if right == column && left.is_constant() {
                let turned = match operator {
                    ">" => "<",
                    ">=" => "<=",
                    "<" => ">",
                    _ => ">=",
                };
                out.push((turned, left.clone()));
            }
        }
        _ => {}
    }
}

/// Reads the usual ways to write a time. Without an offset, it is in `zone`.
pub(crate) fn parse_time(text: &str, zone: chrono_tz::Tz) -> Option<DateTime<Utc>> {
    let text = text.trim();
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Some(time.to_utc());
    }
    let zoned = ["%Y-%m-%d %H:%M:%S%.f%#z", "%Y-%m-%dT%H:%M:%S%.f%#z"];
    let mut zoned = zoned
        .iter()
        .filter_map(|format| DateTime::parse_from_str(text, format).ok());
    if let Some(time) = zoned.next() {
        return Some(time.to_utc());
    }
    let formats = [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M",
    ];
    let mut times = formats
        .iter()
        .filter_map(|format| NaiveDateTime::parse_from_str(text, format).ok());
    let time = times.next().or_else(|| {
        let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
        date.and_hms_opt(0, 0, 0)
    })?;
    local_time(time, zone)
}

/// The moment when clocks in `zone` show `time`. The first one, if there are two. If
/// the clocks skip it, the moment they do.
pub(crate) fn local_time(time: NaiveDateTime, zone: chrono_tz::Tz) -> Option<DateTime<Utc>> {
    let found = zone.from_local_datetime(&time).earliest();
    let found = found.or_else(|| {
        let later = time.checked_add_signed(chrono::Duration::hours(1))?;
        zone.from_local_datetime(&later).earliest()
    });
    found.map(|time| time.to_utc())
}

fn short(text: &str) -> &str {
    text.char_indices()
        .nth(40)
        .map_or(text, |(end, _)| &text[..end])
}
