//! Makes queries in code. Values become parameters of the statement, so any text
//! is safe here.
//!
//! ```
//! use app_query::hogql::build::*;
//!
//! let query = select([
//!     call("toStartOfDay", [field(["timestamp"])]).named("day"),
//!     call("uniq", [field(["person_id"])]).named("users"),
//! ])
//! .from("events")
//! .filter(eq(field(["event"]), "$pageview"))
//! .filter(eq(property("$browser"), "Chrome"))
//! .group_by([field(["day"])])
//! .order_by(field(["day"]), Order::Asc)
//! .limit(1000);
//! assert_eq!(
//!     query.build().to_string(),
//!     "SELECT toStartOfDay(timestamp) AS day, uniq(person_id) AS users FROM events \
//!      WHERE (event = '$pageview') AND (properties.$browser = 'Chrome') \
//!      GROUP BY day ORDER BY day LIMIT 1000"
//! );
//! ```
//!
//! For longer queries, text with placeholders is easier to read:
//!
//! ```
//! use app_query::hogql::build::*;
//!
//! let query = query_template(
//!     "SELECT person_id, min(timestamp) AS first FROM events WHERE {where} GROUP BY person_id",
//!     &[("where", eq(field(["event"]), "signed up"))],
//! )
//! .unwrap();
//! ```

use chrono::{DateTime, NaiveDate, Utc};
use uuid::Uuid;

use super::ast::*;
use super::error::{Error, Result, Span};
use super::parser;

macro_rules! constant_from {
    ($($from:ty => $variant:ident($map:expr)),* $(,)?) => {$(
        impl std::convert::From<$from> for Expr {
            fn from(value: $from) -> Self {
                ExprKind::Constant(Constant::$variant($map(value))).into()
            }
        }
    )*};
}

constant_from! {
    bool => Bool(|v| v),
    i64 => Int(|v| v),
    i32 => Int(i64::from),
    u32 => Int(i64::from),
    f64 => Float(|v| v),
    &str => String(str::to_owned),
    String => String(|v| v),
    DateTime<Utc> => DateTime(|v| v),
    NaiveDate => Date(|v| v),
    Uuid => Uuid(|v| v),
}

impl std::convert::From<Query> for Expr {
    fn from(query: Query) -> Self {
        ExprKind::Subquery(Box::new(query)).into()
    }
}

impl std::convert::From<Expr> for Column {
    fn from(expr: Expr) -> Self {
        Self { expr, alias: None }
    }
}

impl Expr {
    /// This expression as a column with a name.
    pub fn named(self, name: impl Into<String>) -> Column {
        let alias = Some(name.into());
        Column { expr: self, alias }
    }
}

pub fn null() -> Expr {
    ExprKind::Constant(Constant::Null).into()
}

/// `field(["person", "properties", "email"])` is `person.properties.email`. Each
/// part can have any characters.
pub fn field<S: Into<String>>(chain: impl IntoIterator<Item = S>) -> Expr {
    ExprKind::Field(chain.into_iter().map(Into::into).collect()).into()
}

/// A property of the event.
pub fn property(name: &str) -> Expr {
    field(["properties", name])
}

pub fn person_property(name: &str) -> Expr {
    field(["person", "properties", name])
}

pub fn call(name: &str, args: impl IntoIterator<Item = Expr>) -> Expr {
    let call = Call {
        name: name.to_owned(),
        args: args.into_iter().collect(),
        ..Call::default()
    };
    ExprKind::Call(call).into()
}

/// `quantile(0.9)(x)`
pub fn call_with(
    name: &str,
    params: impl IntoIterator<Item = Expr>,
    args: impl IntoIterator<Item = Expr>,
) -> Expr {
    let call = Call {
        name: name.to_owned(),
        params: Some(params.into_iter().collect()),
        args: args.into_iter().collect(),
        ..Call::default()
    };
    ExprKind::Call(call).into()
}

/// `f(args) OVER (window)`
pub fn window_call(name: &str, args: impl IntoIterator<Item = Expr>, window: Window) -> Expr {
    let call = Call {
        name: name.to_owned(),
        args: args.into_iter().collect(),
        over: Some(Over::Window(window)),
        ..Call::default()
    };
    ExprKind::Call(call).into()
}

/// True if there is nothing in the list.
pub fn and(list: impl IntoIterator<Item = Expr>) -> Expr {
    let mut list: Vec<Expr> = list.into_iter().collect();
    match list.len() {
        0 => true.into(),
        1 => list.remove(0),
        _ => ExprKind::And(list).into(),
    }
}

/// False if there is nothing in the list.
pub fn or(list: impl IntoIterator<Item = Expr>) -> Expr {
    let mut list: Vec<Expr> = list.into_iter().collect();
    match list.len() {
        0 => false.into(),
        1 => list.remove(0),
        _ => ExprKind::Or(list).into(),
    }
}

pub fn not(expr: Expr) -> Expr {
    ExprKind::Not(Box::new(expr)).into()
}

pub fn compare(op: CompareOp, left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    let (left, right) = (Box::new(left.into()), Box::new(right.into()));
    ExprKind::Compare { op, left, right }.into()
}

pub fn eq(left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    compare(CompareOp::Eq, left, right)
}

pub fn is_in(left: Expr, list: impl IntoIterator<Item = Expr>) -> Expr {
    compare(CompareOp::In, left, tuple(list))
}

pub fn arithmetic(op: ArithmeticOp, left: impl Into<Expr>, right: impl Into<Expr>) -> Expr {
    let (left, right) = (Box::new(left.into()), Box::new(right.into()));
    ExprKind::Arithmetic { op, left, right }.into()
}

pub fn interval(value: impl Into<Expr>, unit: IntervalUnit) -> Expr {
    let value = Box::new(value.into());
    ExprKind::Interval { value, unit }.into()
}

pub fn tuple(list: impl IntoIterator<Item = Expr>) -> Expr {
    ExprKind::Tuple(list.into_iter().collect()).into()
}

pub fn array(list: impl IntoIterator<Item = Expr>) -> Expr {
    ExprKind::Array(list.into_iter().collect()).into()
}

/// `lambda(["x"], ...)` is `x -> ...`. In the body, `field(["x"])` is the
/// parameter.
pub fn lambda<const N: usize>(params: [&str; N], body: Expr) -> Expr {
    let params = params.iter().map(|name| (*name).to_owned()).collect();
    let body = Box::new(body);
    ExprKind::Lambda { params, body }.into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Asc,
    Desc,
}

pub fn select<C: Into<Column>>(columns: impl IntoIterator<Item = C>) -> SelectBuilder {
    let mut builder = SelectBuilder::default();
    let columns = columns.into_iter().map(Into::into);
    builder.select.columns.extend(columns);
    builder
}

#[derive(Debug, Clone, Default)]
#[must_use]
pub struct SelectBuilder {
    select: Select,
    joins: Vec<Join>,
    having: Vec<Expr>,
    with: Vec<Cte>,
    filters: Vec<Expr>,
    order_by: Vec<OrderBy>,
    limit_by: Option<LimitBy>,
    limit: Option<Expr>,
    offset: Option<Expr>,
}

fn table(source: TableSource, alias: Option<&str>) -> TableRef {
    TableRef {
        source,
        alias: alias.map(str::to_owned),
        span: Span::default(),
    }
}

impl SelectBuilder {
    /// Adds a query that can be used like a table.
    pub fn with(mut self, name: &str, query: Query) -> Self {
        self.with.push(Cte {
            name: name.to_owned(),
            value: CteValue::Query(Box::new(query)),
            span: Span::default(),
        });
        self
    }

    pub fn column(mut self, column: impl Into<Column>) -> Self {
        self.select.columns.push(column.into());
        self
    }

    pub fn distinct(mut self) -> Self {
        self.select.distinct = true;
        self
    }

    fn source(mut self, table: TableRef) -> Self {
        let joins = vec![];
        self.select.from = Some(From { table, joins });
        self
    }

    pub fn from(self, name: &str) -> Self {
        self.source(table(TableSource::Name(name.to_owned()), None))
    }

    pub fn from_as(self, name: &str, alias: &str) -> Self {
        self.source(table(TableSource::Name(name.to_owned()), Some(alias)))
    }

    pub fn from_query(self, query: Query, alias: &str) -> Self {
        self.source(table(TableSource::Query(Box::new(query)), Some(alias)))
    }

    fn join_source(mut self, kind: JoinKind, table: TableRef, on: Expr) -> Self {
        let on = (kind != JoinKind::Cross).then_some(JoinOn::Expr(on));
        self.joins.push(Join { kind, table, on });
        self
    }

    /// Joins to the table of `from`.
    pub fn join(self, kind: JoinKind, name: &str, alias: &str, on: Expr) -> Self {
        let source = TableSource::Name(name.to_owned());
        self.join_source(kind, table(source, Some(alias)), on)
    }

    pub fn join_query(self, kind: JoinKind, query: Query, alias: &str, on: Expr) -> Self {
        let source = TableSource::Query(Box::new(query));
        self.join_source(kind, table(source, Some(alias)), on)
    }

    /// Adds a condition. All of them must be true.
    pub fn filter(mut self, condition: Expr) -> Self {
        self.filters.push(condition);
        self
    }

    pub fn group_by(mut self, by: impl IntoIterator<Item = Expr>) -> Self {
        self.select.group_by.extend(by);
        self
    }

    /// Adds a condition on groups. All of them must be true.
    pub fn having(mut self, condition: Expr) -> Self {
        self.having.push(condition);
        self
    }

    pub fn order_by(mut self, expr: Expr, order: Order) -> Self {
        self.order_by.push(OrderBy {
            expr,
            descending: order == Order::Desc,
            nulls_first: None,
        });
        self
    }

    /// Keeps `limit` rows for each value of `by`.
    pub fn limit_by(mut self, limit: u32, by: impl IntoIterator<Item = Expr>) -> Self {
        self.limit_by = Some(LimitBy {
            limit: limit.into(),
            offset: None,
            by: by.into_iter().collect(),
        });
        self
    }

    pub fn limit(mut self, limit: u32) -> Self {
        self.limit = Some(limit.into());
        self
    }

    pub fn offset(mut self, offset: u32) -> Self {
        self.offset = Some(offset.into());
        self
    }

    pub fn build(mut self) -> Query {
        if !self.filters.is_empty() {
            self.select.filter = Some(and(self.filters));
        }
        if !self.having.is_empty() {
            self.select.having = Some(and(self.having));
        }
        if !self.joins.is_empty() {
            // Without `from`, compiling says that there is no such table.
            let missing = || TableSource::Name("(from is missing)".to_owned());
            let from = self.select.from.get_or_insert_with(|| From {
                table: table(missing(), None),
                joins: vec![],
            });
            from.joins = self.joins;
        }
        Query {
            with: self.with,
            body: Body::Select(Box::new(self.select)),
            order_by: self.order_by,
            limit_by: self.limit_by,
            limit: self.limit,
            offset: self.offset,
            span: Span::default(),
        }
    }
}

pub fn union_all(queries: impl IntoIterator<Item = Query>) -> Query {
    let queries = queries.into_iter().collect();
    let op = SetOp::UnionAll;
    Query {
        with: vec![],
        body: Body::Set { op, queries },
        order_by: vec![],
        limit_by: None,
        limit: None,
        offset: None,
        span: Span::default(),
    }
}

/// Reads a query with `{name}` placeholders and puts expressions in them. Every value
/// must have a place.
pub fn query_template(text: &str, values: &[(&str, Expr)]) -> Result<Query> {
    let mut query = parser::parse_query(text)?;
    let mut used = vec![false; values.len()];
    query.visit_mut(&mut |expr| fill(expr, values, &mut used))?;
    all_used(values, &used)?;
    Ok(query)
}

/// Reads an expression with `{name}` placeholders and puts expressions in them. Every
/// value must have a place.
pub fn expr_template(text: &str, values: &[(&str, Expr)]) -> Result<Expr> {
    let mut expr = parser::parse_expr(text)?;
    let mut used = vec![false; values.len()];
    expr.visit_mut(&mut |expr| fill(expr, values, &mut used))?;
    all_used(values, &used)?;
    Ok(expr)
}

fn all_used(values: &[(&str, Expr)], used: &[bool]) -> Result<()> {
    match values.iter().zip(used).find(|(_, used)| !**used) {
        Some(((name, _), _)) => Err(Error::new(
            format!("`{{{name}}}` is not in the text."),
            Span::default(),
        )),
        None => Ok(()),
    }
}

fn fill(expr: &mut Expr, values: &[(&str, Expr)], used: &mut [bool]) -> Result<()> {
    let ExprKind::Placeholder(path) = &expr.kind else {
        return Ok(());
    };
    let name = path.join(".");
    let Some(index) = values.iter().position(|(other, _)| *other == name) else {
        return Err(Error::new(
            format!("Nothing is given for `{{{name}}}`."),
            expr.span,
        ));
    };
    used[index] = true;
    *expr = values[index].1.clone();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_lost() {
        let on = || eq(field(["e", "person_id"]), field(["p", "id"]));
        let query = select([field(["event"])])
            .join(JoinKind::Inner, "persons", "p", on())
            .from_as("events", "e")
            .having(eq(1, 1))
            .having(eq(2, 2));
        assert_eq!(
            query.build().to_string(),
            "SELECT event FROM events AS e JOIN persons AS p ON e.person_id = p.id \
             HAVING (1 = 1) AND (2 = 2)"
        );
        let query = select([field(["event"])]).join(JoinKind::Inner, "persons", "p", on());
        let env = crate::hogql::Environment::new(app_core::ids::TeamId(1));
        let error = crate::hogql::compile(&query.build(), &env, &Default::default()).unwrap_err();
        assert_eq!(error.message, "There is no table `(from is missing)`.");
        let values = [("a", Expr::from(1)), ("b", Expr::from(2))];
        let error = query_template("SELECT {a}", &values).unwrap_err();
        assert_eq!(error.message, "`{b}` is not in the text.");
        let error = expr_template("1 + {c}", &[]).unwrap_err();
        assert_eq!(error.message, "Nothing is given for `{c}`.");
    }
}
