//! The syntax tree of HogQL. The parser makes it from text and insights make it
//! with [`super::build`]; both go through the same compiler.

use chrono::{DateTime, NaiveDate, Utc};
use uuid::Uuid;

use super::error::{Result, Span};

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Constant(Constant),
    /// `event`, `e.properties.$browser`, `person.properties.email`.
    Field(Vec<String>),
    /// `base[index]`: an array element (from 1), or a key of `properties`.
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
    },
    /// `base.name` or `base.1` where the base is not a plain field.
    Access {
        base: Box<Expr>,
        key: String,
    },
    Call(Call),
    Arithmetic {
        op: ArithmeticOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Compare {
        op: CompareOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Not(Box<Expr>),
    Between {
        expr: Box<Expr>,
        low: Box<Expr>,
        high: Box<Expr>,
        negated: bool,
    },
    Case {
        operand: Option<Box<Expr>>,
        /// Condition and result.
        branches: Vec<(Expr, Expr)>,
        otherwise: Option<Box<Expr>>,
    },
    /// The type is a name such as `Int`, `String` or `Date`.
    Cast {
        expr: Box<Expr>,
        to: String,
    },
    /// `INTERVAL 7 DAY`
    Interval {
        value: Box<Expr>,
        unit: IntervalUnit,
    },
    Tuple(Vec<Expr>),
    Array(Vec<Expr>),
    Lambda {
        params: Vec<String>,
        body: Box<Expr>,
    },
    Subquery(Box<Query>),
    /// `*` or `e.*`
    Asterisk {
        table: Option<String>,
    },
    /// `{filters}`, `{variables.country}`. Must be replaced before compiling.
    Placeholder(Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Constant {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    DateTime(DateTime<Utc>),
    Date(NaiveDate),
    Uuid(Uuid),
}

/// `quantile(0.9)(x)`, `count(DISTINCT x)`, `sum(x) OVER (...)`.
#[derive(Debug, Clone, Default)]
pub struct Call {
    pub name: String,
    /// The first of two argument lists, as in `quantile(0.9)(x)`.
    pub params: Option<Vec<Expr>>,
    pub args: Vec<Expr>,
    pub distinct: bool,
    /// `FILTER (WHERE ...)`
    pub filter: Option<Box<Expr>>,
    pub over: Option<Over>,
}

#[derive(Debug, Clone)]
pub enum Over {
    /// A name from the `WINDOW` clause.
    Named(String),
    Window(Window),
}

#[derive(Debug, Clone, Default)]
pub struct Window {
    pub partition_by: Vec<Expr>,
    pub order_by: Vec<OrderBy>,
    pub frame: Option<Frame>,
}

#[derive(Debug, Clone)]
pub struct Frame {
    pub unit: FrameUnit,
    pub start: FrameBound,
    pub end: Option<FrameBound>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameUnit {
    Rows,
    Range,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameBound {
    UnboundedPreceding,
    Preceding(u32),
    CurrentRow,
    Following(u32),
    UnboundedFollowing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArithmeticOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareOp {
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Like,
    NotLike,
    ILike,
    NotILike,
    In,
    NotIn,
    InCohort,
    NotInCohort,
    /// `=~`
    Regex,
    NotRegex,
    /// `=~*`, ignores case.
    IRegex,
    NotIRegex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntervalUnit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

#[derive(Debug, Clone)]
pub struct Query {
    /// Visible in the whole query, also in every part of a `UNION`.
    pub with: Vec<Cte>,
    pub body: Body,
    pub order_by: Vec<OrderBy>,
    pub limit_by: Option<LimitBy>,
    pub limit: Option<Expr>,
    pub offset: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Body {
    Select(Box<Select>),
    /// Queries with the same number of columns. One is allowed, for
    /// `(SELECT ...) LIMIT 1`.
    Set {
        op: SetOp,
        queries: Vec<Query>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetOp {
    UnionAll,
    UnionDistinct,
    Intersect,
    Except,
}

#[derive(Debug, Clone)]
pub struct Cte {
    pub name: String,
    pub value: CteValue,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum CteValue {
    /// `WITH name AS (SELECT ...)`: a table.
    Query(Box<Query>),
    /// `WITH 1 + 1 AS name`: a value.
    Expr(Expr),
}

#[derive(Debug, Clone, Default)]
pub struct Select {
    pub distinct: bool,
    pub columns: Vec<Column>,
    pub from: Option<From>,
    pub array_join: Option<ArrayJoin>,
    /// `PREWHERE` is read as part of this.
    pub filter: Option<Expr>,
    pub group_by: Vec<Expr>,
    pub having: Option<Expr>,
    pub qualify: Option<Expr>,
    pub windows: Vec<(String, Window)>,
}

#[derive(Debug, Clone)]
pub struct Column {
    pub expr: Expr,
    pub alias: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ArrayJoin {
    /// Keeps rows with an empty array.
    pub left: bool,
    pub columns: Vec<Column>,
}

/// The first table and what is joined to it, in order.
#[derive(Debug, Clone)]
pub struct From {
    pub table: TableRef,
    pub joins: Vec<Join>,
}

#[derive(Debug, Clone)]
pub struct TableRef {
    pub source: TableSource,
    pub alias: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TableSource {
    /// A table of the schema, or a query from `WITH`.
    Name(String),
    Query(Box<Query>),
}

#[derive(Debug, Clone)]
pub struct Join {
    pub kind: JoinKind,
    pub table: TableRef,
    pub on: Option<JoinOn>,
}

#[derive(Debug, Clone)]
pub enum JoinOn {
    Expr(Expr),
    Using(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinKind {
    Inner,
    Left,
    Right,
    Full,
    Cross,
    /// At most one match for each row.
    LeftAny,
    InnerAny,
    LeftSemi,
    LeftAnti,
    LeftAsof,
    InnerAsof,
}

#[derive(Debug, Clone)]
pub struct OrderBy {
    pub expr: Expr,
    pub descending: bool,
    pub nulls_first: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct LimitBy {
    pub limit: Expr,
    pub offset: Option<Expr>,
    pub by: Vec<Expr>,
}

impl std::convert::From<ExprKind> for Expr {
    fn from(kind: ExprKind) -> Self {
        let span = Span::default();
        Self { kind, span }
    }
}

impl Column {
    /// The name in the result: the alias, the last part of a field, or the text.
    pub fn name(&self) -> String {
        match (&self.alias, &self.expr.kind) {
            (Some(alias), _) => alias.clone(),
            (None, ExprKind::Field(chain)) => chain.last().cloned().unwrap_or_default(),
            (None, _) => self.expr.to_string(),
        }
    }
}

type Visit<'a> = dyn FnMut(&mut Expr) -> Result<()> + 'a;

impl Expr {
    /// Calls `visit` for every expression below this one, subqueries included, and
    /// then for this one.
    pub fn visit_mut(&mut self, visit: &mut Visit) -> Result<()> {
        match &mut self.kind {
            ExprKind::Subquery(query) => query.visit_mut(visit)?,
            _ => visit_all(self.children_mut(), visit)?,
        }
        visit(self)
    }

    /// The expressions this one is made of. Not those of a subquery, which are about
    /// other tables.
    pub fn children_mut(&mut self) -> Vec<&mut Expr> {
        match &mut self.kind {
            ExprKind::Constant(_)
            | ExprKind::Field(_)
            | ExprKind::Asterisk { .. }
            | ExprKind::Placeholder(_)
            | ExprKind::Subquery(_) => vec![],
            ExprKind::Index { base, index } => vec![base, index],
            ExprKind::Access { base: expr, .. }
            | ExprKind::Not(expr)
            | ExprKind::Cast { expr, .. }
            | ExprKind::Interval { value: expr, .. }
            | ExprKind::Lambda { body: expr, .. } => vec![expr],
            ExprKind::Arithmetic { left, right, .. } | ExprKind::Compare { left, right, .. } => {
                vec![left, right]
            }
            ExprKind::And(list)
            | ExprKind::Or(list)
            | ExprKind::Tuple(list)
            | ExprKind::Array(list) => list.iter_mut().collect(),
            ExprKind::Between {
                expr, low, high, ..
            } => vec![expr, low, high],
            ExprKind::Case {
                operand,
                branches,
                otherwise,
            } => {
                let mut all: Vec<&mut Expr> = operand.as_deref_mut().into_iter().collect();
                for (condition, result) in branches {
                    all.extend([condition, result]);
                }
                all.extend(otherwise.as_deref_mut());
                all
            }
            ExprKind::Call(call) => {
                let mut all: Vec<&mut Expr> = call.params.iter_mut().flatten().collect();
                all.extend(&mut call.args);
                all.extend(call.filter.as_deref_mut());
                if let Some(Over::Window(window)) = &mut call.over {
                    all.extend(&mut window.partition_by);
                    all.extend(window.order_by.iter_mut().map(|order| &mut order.expr));
                }
                all
            }
        }
    }

    /// Puts the name of a table before every field that begins with one of its
    /// columns, so that columns of other tables and aliases are not in the way.
    pub fn qualify(&mut self, table: &str, has: &dyn Fn(&str) -> bool) {
        match &mut self.kind {
            ExprKind::Field(chain) => {
                let own = |name: &String| name != table && has(name);
                if chain.first().is_some_and(own) {
                    chain.insert(0, table.to_owned());
                }
            }
            ExprKind::Lambda { params, body } => {
                // These hide columns with the same name.
                let params = params.clone();
                body.qualify(table, &|name| {
                    has(name) && !params.iter().any(|param| param == name)
                });
            }
            _ => {
                for child in self.children_mut() {
                    child.qualify(table, has);
                }
            }
        }
    }
}

fn visit_all<'a>(list: impl IntoIterator<Item = &'a mut Expr>, visit: &mut Visit) -> Result<()> {
    list.into_iter().try_for_each(|expr| expr.visit_mut(visit))
}

impl Window {
    fn visit_mut(&mut self, visit: &mut Visit) -> Result<()> {
        visit_all(&mut self.partition_by, visit)?;
        visit_all(self.order_by.iter_mut().map(|order| &mut order.expr), visit)
    }
}

impl Query {
    /// Calls `visit` for every expression of the query, the inner ones first.
    pub fn visit_mut(&mut self, visit: &mut Visit) -> Result<()> {
        for cte in &mut self.with {
            match &mut cte.value {
                CteValue::Query(query) => query.visit_mut(visit)?,
                CteValue::Expr(expr) => expr.visit_mut(visit)?,
            }
        }
        match &mut self.body {
            Body::Select(select) => select.visit_mut(visit)?,
            Body::Set { queries, .. } => {
                for query in queries {
                    query.visit_mut(visit)?;
                }
            }
        }
        visit_all(self.order_by.iter_mut().map(|order| &mut order.expr), visit)?;
        if let Some(limit_by) = &mut self.limit_by {
            limit_by.limit.visit_mut(visit)?;
            visit_all(&mut limit_by.offset, visit)?;
            visit_all(&mut limit_by.by, visit)?;
        }
        visit_all(&mut self.limit, visit)?;
        visit_all(&mut self.offset, visit)
    }
}

impl Select {
    fn visit_mut(&mut self, visit: &mut Visit) -> Result<()> {
        if let Some(from) = &mut self.from {
            from.table.visit_mut(visit)?;
            for join in &mut from.joins {
                join.table.visit_mut(visit)?;
                if let Some(JoinOn::Expr(on)) = &mut join.on {
                    on.visit_mut(visit)?;
                }
            }
        }
        if let Some(join) = &mut self.array_join {
            visit_all(
                join.columns.iter_mut().map(|column| &mut column.expr),
                visit,
            )?;
        }
        visit_all(
            self.columns.iter_mut().map(|column| &mut column.expr),
            visit,
        )?;
        visit_all(&mut self.filter, visit)?;
        visit_all(&mut self.group_by, visit)?;
        visit_all(&mut self.having, visit)?;
        visit_all(&mut self.qualify, visit)?;
        for (_, window) in &mut self.windows {
            window.visit_mut(visit)?;
        }
        Ok(())
    }
}

impl TableRef {
    fn visit_mut(&mut self, visit: &mut Visit) -> Result<()> {
        match &mut self.source {
            TableSource::Name(_) => Ok(()),
            TableSource::Query(query) => query.visit_mut(visit),
        }
    }
}

impl CompareOp {
    pub fn is_negative(self) -> bool {
        matches!(
            self,
            Self::NotEq
                | Self::NotLike
                | Self::NotILike
                | Self::NotIn
                | Self::NotInCohort
                | Self::NotRegex
                | Self::NotIRegex
        )
    }
}
