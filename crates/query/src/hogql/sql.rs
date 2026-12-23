//! The ClickHouse statement as a tree, and its text.
//!
//! Two things hold by construction. A table is only reachable through [`Scan`],
//! which always filters on the team. And there is no variant that takes text from
//! outside: names are fixed or generated, and values go into [`Params`].

use std::collections::HashMap;
use std::fmt::{Display, Formatter, Result, Write as _};

use app_core::ids::TeamId;

/// A name in the statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Name {
    Fixed(&'static str),
    /// A letter for the kind, and a number that is used once in the statement.
    Made(char, u32),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Sql {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// A text from our own code.
    Text(&'static str),
    /// Index into [`Params`].
    Param(usize),
    /// A column, an alias or a parameter of a lambda.
    Name(Name),
    /// A column of a table or subquery.
    Column(Name, Name),
    Call(Box<Function>),
    /// All arguments with the operator between them.
    Infix(&'static str, Vec<Sql>),
    Lambda(Vec<Name>, Box<Sql>),
    Tuple(Vec<Sql>),
    Array(Vec<Sql>),
    Query(Box<Query>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Function {
    pub name: FunctionName,
    pub params: Option<Vec<Sql>>,
    pub distinct: bool,
    pub args: Vec<Sql>,
    pub filter: Option<Sql>,
    pub over: Option<Over>,
}

/// A function with its combinators: `sum` and `["If"]`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FunctionName(pub &'static str, pub Vec<&'static str>);

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Over {
    Named(Name),
    Window(Window),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Window {
    pub partition_by: Vec<Sql>,
    pub order_by: Vec<OrderBy>,
    /// Written by the syntax tree, which has only numbers and keywords in it.
    pub frame: Option<Frame>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Frame {
    pub rows: bool,
    pub start: Bound,
    pub end: Option<Bound>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Bound {
    Fixed(&'static str),
    Rows(u32, &'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OrderBy {
    pub by: Sql,
    pub descending: bool,
    pub nulls_first: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Query {
    pub with: Vec<(Name, Query)>,
    pub body: Body,
    pub order_by: Vec<OrderBy>,
    pub limit_by: Option<(Sql, Option<Sql>, Vec<Sql>)>,
    pub limit: Option<Sql>,
    pub offset: Option<Sql>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Body {
    Select(Box<Select>),
    Set(&'static str, Vec<Query>),
}

impl Default for Body {
    fn default() -> Self {
        Self::Select(Box::default())
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Select {
    pub distinct: bool,
    pub columns: Vec<(Sql, Name)>,
    pub from: Option<Source>,
    pub joins: Vec<Join>,
    pub array_join: Option<(bool, Vec<(Sql, Name)>)>,
    pub filter: Option<Sql>,
    pub group_by: Vec<Sql>,
    pub having: Option<Sql>,
    pub windows: Vec<(Name, Window)>,
    pub qualify: Option<Sql>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Source {
    Table(Scan),
    Query(Box<Query>, Name),
    /// A query of the `WITH` clause, and its name here.
    With(Name, Name),
}

/// Reads the newest version of the rows of one team.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Scan {
    pub table: Table,
    /// Columns that `*` leaves out since they are made from others.
    pub more: Vec<&'static str>,
    pub team: TeamId,
    pub name: Name,
    pub only: Option<Only>,
    /// Limits on the time of the events that `only` looks for, as operator and constant.
    /// An event that the query wants is within them itself, so its id is found.
    pub bounds: Vec<(&'static str, Sql)>,
}

/// Events: only those of some distinct ids. That can still be events of others, so the
/// query must filter too.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Only {
    /// The ids that this person has or had.
    Person(Sql),
    /// The ids that have an event of this group. First the column with its key.
    Group(&'static str, Sql),
    /// The events with these ids. All versions of an event have the same id.
    Events(Sql),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Join {
    pub kind: &'static str,
    pub source: Source,
    pub on: Option<Sql>,
}

/// The tables in ClickHouse that queries may read. All have a column `team_id` and
/// collapse rows with the same key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Table {
    Events,
    /// Made from the events. Its rows are only parts of sessions.
    Sessions,
    Persons,
    PersonOverrides,
    Groups,
    CohortMembers,
    ReplayBlocks,
    /// Log lines and spans are written once and have no versions.
    Logs,
    Spans,
}

impl Table {
    fn name(self) -> &'static str {
        match self {
            Self::Events => "events",
            Self::Sessions => "sessions",
            Self::Persons => "persons",
            Self::PersonOverrides => "person_overrides",
            Self::Groups => "groups",
            Self::CohortMembers => "cohort_members",
            Self::ReplayBlocks => "replay_blocks",
            Self::Logs => "logs",
            Self::Spans => "trace_spans",
        }
    }
}

/// Values of the statement, by number.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Params(pub Vec<Param>);

/// Values while the statement is made.
#[derive(Default)]
pub(crate) struct Values {
    pub list: Vec<Param>,
    known: HashMap<Param, usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Param {
    /// Its type in ClickHouse.
    pub kind: &'static str,
    pub value: ParamValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ParamValue {
    Text(String),
    List(Vec<String>),
}

impl Values {
    /// Equal values share a parameter.
    pub(crate) fn add(&mut self, kind: &'static str, value: ParamValue) -> Sql {
        let param = Param { kind, value };
        let index = *self.known.entry(param).or_insert_with_key(|param| {
            self.list.push(param.clone());
            self.list.len() - 1
        });
        Sql::Param(index)
    }
}

// Making

pub(crate) fn func(name: &'static str, args: impl Into<Vec<Sql>>) -> Sql {
    Sql::Call(Box::new(Function {
        name: FunctionName(name, vec![]),
        params: None,
        distinct: false,
        args: args.into(),
        filter: None,
        over: None,
    }))
}

pub(crate) fn infix(operator: &'static str, left: Sql, right: Sql) -> Sql {
    Sql::Infix(operator, vec![left, right])
}

pub(crate) fn query(select: Select) -> Query {
    Query {
        body: Body::Select(Box::new(select)),
        ..Query::default()
    }
}

/// Joined with `AND`, or nothing for an empty list.
pub(crate) fn all(mut list: Vec<Sql>) -> Option<Sql> {
    match list.len() {
        0 | 1 => list.pop(),
        _ => Some(Sql::Infix("AND", list)),
    }
}

impl Sql {
    /// No columns and no subqueries, so it can move to another query.
    pub(crate) fn is_constant(&self) -> bool {
        match self {
            Self::Null | Self::Bool(_) | Self::Int(_) | Self::Float(_) => true,
            Self::Text(_) | Self::Param(_) => true,
            Self::Name(_) | Self::Column(..) | Self::Query(_) | Self::Lambda(..) => false,
            Self::Call(call) => {
                let plain = call.over.is_none() && call.filter.is_none() && call.params.is_none();
                // `arrayJoin` makes rows, and aggregates need them.
                let safe = ["now64", "toStartOfDay", "toStartOfMonth", "toStartOfWeek"];
                let safe = safe.contains(&call.name.0)
                    || call.name.0.starts_with("toInterval")
                    || ["toTimeZone", "toDateTime64", "toDate"].contains(&call.name.0);
                plain && safe && call.args.iter().all(Self::is_constant)
            }
            Self::Infix(_, args) => args.iter().all(Self::is_constant),
            Self::Tuple(_) | Self::Array(_) => false,
        }
    }
}

// Writing

/// Longer statements are refused.
pub(crate) const MAX_SQL: usize = 500_000;

pub(crate) struct Writer<'a> {
    out: String,
    params: &'a Values,
    /// Those that are in the text. Compiling can make some that are not needed.
    used: Vec<usize>,
    /// The new number of each parameter that is used.
    numbers: HashMap<usize, usize>,
}

impl<'a> Writer<'a> {
    /// `None` if the text gets too long.
    pub(crate) fn write(query: &Query, params: &'a Values) -> Option<(String, Params)> {
        let mut writer = Self {
            out: String::new(),
            params,
            used: vec![],
            numbers: HashMap::new(),
        };
        writer.query(query);
        if writer.out.len() > MAX_SQL {
            return None;
        }
        let used = writer.used.iter().map(|&index| params.list[index].clone());
        let used = Params(used.collect());
        Some((writer.out, used))
    }

    fn put(&mut self, value: impl Display) {
        if self.out.len() <= MAX_SQL {
            // Writing to a string cannot fail.
            let _ = write!(self.out, "{value}");
        }
    }

    fn list<T>(&mut self, items: &[T], separator: &str, mut item: impl FnMut(&mut Self, &T)) {
        for (index, value) in items.iter().enumerate() {
            if index > 0 {
                self.put(separator);
            }
            item(self, value);
        }
    }

    fn all(&mut self, items: &[Sql]) {
        self.list(items, ", ", Self::sql);
    }

    fn sql(&mut self, sql: &Sql) {
        match sql {
            Sql::Null => self.put("NULL"),
            Sql::Bool(value) => self.put(value),
            Sql::Int(value) if *value < 0 => self.put(format_args!("({value})")),
            Sql::Int(value) => self.put(value),
            Sql::Float(value) if *value < 0.0 => self.put(format_args!("({value:?})")),
            Sql::Float(value) => self.put(format_args!("{value:?}")),
            Sql::Text(text) => {
                let text = text.replace('\\', "\\\\").replace('\'', "\\'");
                self.put(format_args!("'{text}'"));
            }
            Sql::Param(index) => {
                let kind = self.params.list[*index].kind;
                let number = *self.numbers.entry(*index).or_insert_with(|| {
                    self.used.push(*index);
                    self.used.len() - 1
                });
                self.put(format_args!("{{p{number}:{kind}}}"));
            }
            Sql::Name(name) => self.put(name),
            Sql::Column(table, column) => self.put(format_args!("{table}.{column}")),
            Sql::Call(call) => self.call(call),
            Sql::Infix(operator, args) => {
                self.put("(");
                let separator = format!(" {operator} ");
                self.list(args, &separator, Self::sql);
                self.put(")");
            }
            Sql::Lambda(params, body) => {
                self.put("(");
                self.list(params, ", ", |writer, name| writer.put(name));
                self.put(") -> ");
                self.sql(body);
            }
            Sql::Tuple(items) => {
                self.put("tuple(");
                self.all(items);
                self.put(")");
            }
            Sql::Array(items) => {
                self.put("[");
                self.all(items);
                self.put("]");
            }
            Sql::Query(query) => {
                self.put("(");
                self.query(query);
                self.put(")");
            }
        }
    }

    fn call(&mut self, call: &Function) {
        let FunctionName(name, combinators) = &call.name;
        self.put(name);
        combinators.iter().for_each(|part| self.put(part));
        if let Some(params) = &call.params {
            self.put("(");
            self.all(params);
            self.put(")");
        }
        self.put(if call.distinct { "(DISTINCT " } else { "(" });
        self.all(&call.args);
        self.put(")");
        if let Some(filter) = &call.filter {
            self.put(" FILTER (WHERE ");
            self.sql(filter);
            self.put(")");
        }
        match &call.over {
            None => {}
            Some(Over::Named(name)) => self.put(format_args!(" OVER {name}")),
            Some(Over::Window(window)) => {
                self.put(" OVER (");
                self.window(window);
                self.put(")");
            }
        }
    }

    fn window(&mut self, window: &Window) {
        let mut space = "";
        if !window.partition_by.is_empty() {
            self.put("PARTITION BY ");
            self.all(&window.partition_by);
            space = " ";
        }
        if !window.order_by.is_empty() {
            self.put(space);
            self.order_by(&window.order_by);
            space = " ";
        }
        if let Some(Frame { rows, start, end }) = &window.frame {
            self.put(space);
            self.put(if *rows { "ROWS " } else { "RANGE " });
            match end {
                Some(end) => self.put(format_args!("BETWEEN {start} AND {end}")),
                None => self.put(start),
            }
        }
    }

    fn order_by(&mut self, order_by: &[OrderBy]) {
        self.put("ORDER BY ");
        self.list(order_by, ", ", |writer, order| {
            writer.sql(&order.by);
            writer.put(if order.descending { " DESC" } else { "" });
            writer.put(match order.nulls_first {
                None => "",
                Some(true) => " NULLS FIRST",
                Some(false) => " NULLS LAST",
            });
        });
    }

    fn query(&mut self, query: &Query) {
        if !query.with.is_empty() {
            self.put("WITH ");
            self.list(&query.with, ", ", |writer, (name, query)| {
                writer.put(format_args!("{name} AS ("));
                writer.query(query);
                writer.put(")");
            });
            self.put(" ");
        }
        match &query.body {
            Body::Select(select) => self.select(select),
            Body::Set(operator, queries) => {
                let separator = format!(" {operator} ");
                self.list(queries, &separator, |writer, query| {
                    writer.put("(");
                    writer.query(query);
                    writer.put(")");
                });
            }
        }
        if !query.order_by.is_empty() {
            self.put(" ");
            self.order_by(&query.order_by);
        }
        if let Some((limit, offset, by)) = &query.limit_by {
            self.limit(Some(limit), offset.as_ref());
            self.put(" BY ");
            self.all(by);
        }
        self.limit(query.limit.as_ref(), query.offset.as_ref());
    }

    fn limit(&mut self, limit: Option<&Sql>, offset: Option<&Sql>) {
        if let Some(limit) = limit {
            self.put(" LIMIT ");
            self.sql(limit);
        }
        if let Some(offset) = offset {
            self.put(" OFFSET ");
            self.sql(offset);
        }
    }

    fn select(&mut self, select: &Select) {
        self.put(if select.distinct {
            "SELECT DISTINCT "
        } else {
            "SELECT "
        });
        self.columns(&select.columns);
        if let Some(from) = &select.from {
            self.put(" FROM ");
            self.source(from);
        }
        for join in &select.joins {
            self.put(format_args!(" {} JOIN ", join.kind));
            self.source(&join.source);
            self.clause(" ON ", join.on.as_ref());
        }
        if let Some((left, columns)) = &select.array_join {
            self.put(if *left {
                " LEFT ARRAY JOIN "
            } else {
                " ARRAY JOIN "
            });
            self.columns(columns);
        }
        self.clause(" WHERE ", select.filter.as_ref());
        if !select.group_by.is_empty() {
            self.put(" GROUP BY ");
            self.all(&select.group_by);
        }
        self.clause(" HAVING ", select.having.as_ref());
        if !select.windows.is_empty() {
            self.put(" WINDOW ");
            self.list(&select.windows, ", ", |writer, (name, window)| {
                writer.put(format_args!("{name} AS ("));
                writer.window(window);
                writer.put(")");
            });
        }
        self.clause(" QUALIFY ", select.qualify.as_ref());
    }

    fn columns(&mut self, columns: &[(Sql, Name)]) {
        self.list(columns, ", ", |writer, (sql, name)| {
            writer.sql(sql);
            writer.put(format_args!(" AS {name}"));
        });
    }

    fn clause(&mut self, keyword: &str, sql: Option<&Sql>) {
        if let Some(sql) = sql {
            self.put(keyword);
            self.sql(sql);
        }
    }

    fn source(&mut self, source: &Source) {
        match source {
            Source::Table(Scan {
                table,
                more,
                team,
                name,
                only,
                bounds,
            }) => {
                // Queries join the parts of sessions themselves.
                let last = match table {
                    Table::Sessions | Table::Logs | Table::Spans => "",
                    _ => " FINAL",
                };
                let table = table.name();
                self.put("(SELECT *");
                more.iter()
                    .for_each(|column| self.put(format_args!(", {column}")));
                self.put(format_args!(" FROM {table}{last}"));
                if let Some(Only::Events(ids)) = only {
                    // Also before the versions are compared, for the same reason.
                    self.put(" PREWHERE uuid IN ");
                    self.sql(ids);
                } else if let Some(only) = only {
                    // Before the versions of an event are compared, which is right
                    // because they all have the same distinct id.
                    let (column, value) = match only {
                        Only::Group(column, key) => (*column, key),
                        Only::Person(id) | Only::Events(id) => ("person_id", id),
                    };
                    self.put(format_args!(
                        " PREWHERE distinct_id IN (SELECT distinct_id FROM events \
                         WHERE team_id = {team} AND {column} = "
                    ));
                    self.sql(value);
                    for (operator, limit) in bounds {
                        self.put(format_args!(" AND timestamp {operator} "));
                        self.sql(limit);
                    }
                    if let Only::Person(id) = only {
                        self.put(format_args!(
                            " UNION DISTINCT SELECT distinct_id FROM person_overrides FINAL \
                             WHERE team_id = {team} AND is_deleted = 0 AND person_id = "
                        ));
                        self.sql(id);
                    }
                    self.put(")");
                }
                self.put(format_args!(" WHERE team_id = {team}) AS {name}"));
            }
            Source::Query(query, name) => {
                self.put("(");
                self.query(query);
                self.put(format_args!(") AS {name}"));
            }
            Source::With(query, name) => self.put(format_args!("{query} AS {name}")),
        }
    }
}

impl Display for Name {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        match self {
            Self::Fixed(name) => f.write_str(name),
            Self::Made(kind, number) => write!(f, "{kind}{number}"),
        }
    }
}

impl Display for Bound {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        match self {
            Self::Fixed(text) => f.write_str(text),
            Self::Rows(rows, direction) => write!(f, "{rows} {direction}"),
        }
    }
}
