//! The tree as HogQL text. Reading the text gives the same tree.

use std::fmt::{Display, Formatter, Result};

use super::ast::*;
use super::parser::is_reserved;

/// Writes `items` with `separator` between them.
fn join<T: Display>(f: &mut Formatter<'_>, items: &[T], separator: &str) -> Result {
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            f.write_str(separator)?;
        }
        item.fmt(f)?;
    }
    Ok(())
}

/// A name, in backticks if it needs them.
struct Name<'a>(&'a str);

impl Display for Name<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        let mut chars = self.0.chars();
        let start = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$');
        let plain = start && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
        let literal = ["null", "true", "false"]
            .iter()
            .any(|word| word.eq_ignore_ascii_case(self.0));
        if plain && !literal && !is_reserved(self.0) {
            return f.write_str(self.0);
        }
        quote(f, self.0, '`')
    }
}

fn quote(f: &mut Formatter<'_>, text: &str, quote: char) -> Result {
    write!(f, "{quote}")?;
    for c in text.chars() {
        match c {
            '\\' => f.write_str("\\\\")?,
            '\0' => f.write_str("\\0")?,
            '\n' => f.write_str("\\n")?,
            '\r' => f.write_str("\\r")?,
            '\t' => f.write_str("\\t")?,
            c if c == quote => write!(f, "\\{quote}")?,
            c => write!(f, "{c}")?,
        }
    }
    write!(f, "{quote}")
}

/// An operand: in parentheses unless it is a value, a field or a call.
struct Operand<'a>(&'a Expr);

impl Display for Operand<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        let negative = match &self.0.kind {
            ExprKind::Constant(Constant::Int(n)) => *n < 0,
            ExprKind::Constant(Constant::Float(n)) => *n < 0.0,
            _ => false,
        };
        let open = matches!(
            self.0.kind,
            ExprKind::Arithmetic { .. }
                | ExprKind::Compare { .. }
                | ExprKind::And(_)
                | ExprKind::Or(_)
                | ExprKind::Between { .. }
                | ExprKind::Lambda { .. }
                | ExprKind::Interval { .. }
        );
        match open || negative {
            true => write!(f, "({})", self.0),
            false => self.0.fmt(f),
        }
    }
}

impl Display for Expr {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        match &self.kind {
            ExprKind::Constant(constant) => constant.fmt(f),
            ExprKind::Field(chain) => {
                let names: Vec<Name> = chain.iter().map(|name| Name(name)).collect();
                join(f, &names, ".")
            }
            ExprKind::Index { base, index } => write!(f, "{}[{index}]", Operand(base)),
            ExprKind::Access { base, key } => {
                // `(a).b`, since `a.b` is one field.
                match base.kind {
                    ExprKind::Field(_) | ExprKind::Constant(_) => write!(f, "({base}).")?,
                    _ => write!(f, "{}.", Operand(base))?,
                }
                match key.bytes().all(|c| c.is_ascii_digit()) {
                    true => f.write_str(key),
                    false => Name(key).fmt(f),
                }
            }
            ExprKind::Call(call) => call.fmt(f),
            ExprKind::Arithmetic { op, left, right } => {
                let op = match op {
                    ArithmeticOp::Add => '+',
                    ArithmeticOp::Sub => '-',
                    ArithmeticOp::Mul => '*',
                    ArithmeticOp::Div => '/',
                    ArithmeticOp::Mod => '%',
                };
                write!(f, "{} {op} {}", Operand(left), Operand(right))
            }
            ExprKind::Compare { op, left, right } => {
                write!(f, "{} {op} {}", Operand(left), Operand(right))
            }
            ExprKind::And(list) => operands(f, list, " AND ", "true"),
            ExprKind::Or(list) => operands(f, list, " OR ", "false"),
            ExprKind::Not(expr) => write!(f, "not({expr})"),
            ExprKind::Between {
                expr,
                low,
                high,
                negated,
            } => {
                let not = if *negated { "NOT " } else { "" };
                let (expr, low, high) = (Operand(expr), Operand(low), Operand(high));
                write!(f, "{expr} {not}BETWEEN {low} AND {high}")
            }
            ExprKind::Case {
                operand,
                branches,
                otherwise,
            } => {
                f.write_str("CASE")?;
                if let Some(operand) = operand {
                    write!(f, " {operand}")?;
                }
                for (condition, result) in branches {
                    write!(f, " WHEN {condition} THEN {result}")?;
                }
                if let Some(otherwise) = otherwise {
                    write!(f, " ELSE {otherwise}")?;
                }
                f.write_str(" END")
            }
            ExprKind::Cast { expr, to } => write!(f, "CAST({expr} AS {})", Name(to)),
            ExprKind::Interval { value, unit } => {
                write!(f, "INTERVAL {} {}", Operand(value), unit.name())
            }
            ExprKind::Tuple(list) => {
                f.write_str("(")?;
                join(f, list, ", ")?;
                // `(a,)` is a tuple, `(a)` is not.
                f.write_str(if list.len() == 1 { ",)" } else { ")" })
            }
            ExprKind::Array(list) => {
                f.write_str("[")?;
                join(f, list, ", ")?;
                f.write_str("]")
            }
            ExprKind::Lambda { params, body } => {
                let names: Vec<Name> = params.iter().map(|name| Name(name)).collect();
                f.write_str("(")?;
                join(f, &names, ", ")?;
                write!(f, ") -> {body}")
            }
            ExprKind::Subquery(query) => write!(f, "({query})"),
            ExprKind::Asterisk { table: None } => f.write_str("*"),
            ExprKind::Asterisk { table: Some(table) } => write!(f, "{}.*", Name(table)),
            ExprKind::Placeholder(path) => {
                let names: Vec<Name> = path.iter().map(|name| Name(name)).collect();
                f.write_str("{")?;
                join(f, &names, ".")?;
                f.write_str("}")
            }
        }
    }
}

fn operands(f: &mut Formatter<'_>, list: &[Expr], separator: &str, empty: &str) -> Result {
    match list {
        [] => f.write_str(empty),
        [only] => only.fmt(f),
        _ => join(f, &list.iter().map(Operand).collect::<Vec<_>>(), separator),
    }
}

impl Display for Constant {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        match self {
            Self::Null => f.write_str("NULL"),
            Self::Bool(value) => value.fmt(f),
            Self::Int(value) => value.fmt(f),
            // Always with a dot or an exponent, so that it stays a float.
            Self::Float(value) => write!(f, "{value:?}"),
            Self::String(value) => quote(f, value, '\''),
            Self::DateTime(value) => {
                let text = value.to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
                write!(f, "toDateTime('{text}')")
            }
            Self::Date(value) => write!(f, "toDate('{value}')"),
            Self::Uuid(value) => write!(f, "toUUID('{value}')"),
        }
    }
}

impl Display for CompareOp {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str(match self {
            Self::Eq => "=",
            Self::NotEq => "!=",
            Self::Lt => "<",
            Self::LtEq => "<=",
            Self::Gt => ">",
            Self::GtEq => ">=",
            Self::Like => "LIKE",
            Self::NotLike => "NOT LIKE",
            Self::ILike => "ILIKE",
            Self::NotILike => "NOT ILIKE",
            Self::In => "IN",
            Self::NotIn => "NOT IN",
            Self::InCohort => "IN COHORT",
            Self::NotInCohort => "NOT IN COHORT",
            Self::Regex => "=~",
            Self::NotRegex => "!~",
            Self::IRegex => "=~*",
            Self::NotIRegex => "!~*",
        })
    }
}

impl Display for Call {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        let placeholder = self.name.strip_prefix('{');
        if let Some(path) = placeholder.and_then(|path| path.strip_suffix('}')) {
            write!(f, "{{{path}(")?;
            match path {
                "filters.interval" => join(f, &self.args, ", ")?,
                // Each name is before its expression.
                _ => {
                    let (pairs, _) = self.args.as_chunks::<2>();
                    let pairs = pairs.iter();
                    let pairs = pairs.map(|[name, value]| format!("{value} AS {name}"));
                    join(f, &pairs.collect::<Vec<_>>(), ", ")?;
                }
            }
            return f.write_str(")}");
        }
        // Reserved names such as `left` are fine before a parenthesis.
        let plain = self
            .name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_');
        match plain {
            true => f.write_str(&self.name)?,
            false => Name(&self.name).fmt(f)?,
        }
        if let Some(params) = &self.params {
            f.write_str("(")?;
            join(f, params, ", ")?;
            f.write_str(")")?;
        }
        f.write_str(if self.distinct { "(DISTINCT " } else { "(" })?;
        join(f, &self.args, ", ")?;
        f.write_str(")")?;
        if let Some(filter) = &self.filter {
            write!(f, " FILTER (WHERE {filter})")?;
        }
        match &self.over {
            None => Ok(()),
            Some(Over::Named(name)) => write!(f, " OVER {}", Name(name)),
            Some(Over::Window(window)) => write!(f, " OVER ({window})"),
        }
    }
}

impl Display for Window {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        let mut space = "";
        if !self.partition_by.is_empty() {
            f.write_str("PARTITION BY ")?;
            join(f, &self.partition_by, ", ")?;
            space = " ";
        }
        if !self.order_by.is_empty() {
            write!(f, "{space}ORDER BY ")?;
            join(f, &self.order_by, ", ")?;
            space = " ";
        }
        if let Some(frame) = &self.frame {
            write!(f, "{space}{frame}")?;
        }
        Ok(())
    }
}

impl Display for Frame {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str(match self.unit {
            FrameUnit::Rows => "ROWS ",
            FrameUnit::Range => "RANGE ",
        })?;
        match &self.end {
            None => self.start.fmt(f),
            Some(end) => write!(f, "BETWEEN {} AND {end}", self.start),
        }
    }
}

impl Display for FrameBound {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        match self {
            Self::UnboundedPreceding => f.write_str("UNBOUNDED PRECEDING"),
            Self::Preceding(rows) => write!(f, "{rows} PRECEDING"),
            Self::CurrentRow => f.write_str("CURRENT ROW"),
            Self::Following(rows) => write!(f, "{rows} FOLLOWING"),
            Self::UnboundedFollowing => f.write_str("UNBOUNDED FOLLOWING"),
        }
    }
}

impl Display for OrderBy {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        self.expr.fmt(f)?;
        if self.descending {
            f.write_str(" DESC")?;
        }
        f.write_str(match self.nulls_first {
            None => "",
            Some(true) => " NULLS FIRST",
            Some(false) => " NULLS LAST",
        })
    }
}

impl Display for Column {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        self.expr.fmt(f)?;
        match &self.alias {
            Some(alias) => write!(f, " AS {}", Name(alias)),
            None => Ok(()),
        }
    }
}

impl Display for Cte {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        match &self.value {
            CteValue::Query(query) => write!(f, "{} AS ({query})", Name(&self.name)),
            CteValue::Expr(expr) => write!(f, "{expr} AS {}", Name(&self.name)),
        }
    }
}

impl Display for Query {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        if !self.with.is_empty() {
            f.write_str("WITH ")?;
            join(f, &self.with, ", ")?;
            f.write_str(" ")?;
        }
        match &self.body {
            Body::Select(select) => select.fmt(f)?,
            Body::Set { op, queries } => {
                let op = match op {
                    SetOp::UnionAll => " UNION ALL ",
                    SetOp::UnionDistinct => " UNION DISTINCT ",
                    SetOp::Intersect => " INTERSECT ",
                    SetOp::Except => " EXCEPT ",
                };
                for (index, query) in queries.iter().enumerate() {
                    f.write_str(if index > 0 { op } else { "" })?;
                    write!(f, "({query})")?;
                }
            }
        }
        if !self.order_by.is_empty() {
            f.write_str(" ORDER BY ")?;
            join(f, &self.order_by, ", ")?;
        }
        if let Some(LimitBy { limit, offset, by }) = &self.limit_by {
            write!(f, " LIMIT {limit}")?;
            if let Some(offset) = offset {
                write!(f, " OFFSET {offset}")?;
            }
            f.write_str(" BY ")?;
            join(f, by, ", ")?;
        }
        if let Some(limit) = &self.limit {
            write!(f, " LIMIT {limit}")?;
        }
        match &self.offset {
            Some(offset) => write!(f, " OFFSET {offset}"),
            None => Ok(()),
        }
    }
}

impl Display for Select {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str(if self.distinct {
            "SELECT DISTINCT "
        } else {
            "SELECT "
        })?;
        join(f, &self.columns, ", ")?;
        if let Some(from) = &self.from {
            write!(f, " FROM {}", from.table)?;
            join_tables(f, &from.joins)?;
        }
        if let Some(array_join) = &self.array_join {
            f.write_str(if array_join.left {
                " LEFT ARRAY JOIN "
            } else {
                " ARRAY JOIN "
            })?;
            join(f, &array_join.columns, ", ")?;
        }
        if let Some(filter) = &self.filter {
            write!(f, " WHERE {filter}")?;
        }
        if !self.group_by.is_empty() {
            f.write_str(" GROUP BY ")?;
            join(f, &self.group_by, ", ")?;
        }
        if let Some(having) = &self.having {
            write!(f, " HAVING {having}")?;
        }
        for (index, (name, window)) in self.windows.iter().enumerate() {
            f.write_str(if index == 0 { " WINDOW " } else { ", " })?;
            write!(f, "{} AS ({window})", Name(name))?;
        }
        match &self.qualify {
            Some(qualify) => write!(f, " QUALIFY {qualify}"),
            None => Ok(()),
        }
    }
}

fn join_tables(f: &mut Formatter<'_>, joins: &[Join]) -> Result {
    for join_ in joins {
        let kind = match join_.kind {
            JoinKind::Inner => "JOIN",
            JoinKind::Left => "LEFT JOIN",
            JoinKind::Right => "RIGHT JOIN",
            JoinKind::Full => "FULL JOIN",
            JoinKind::Cross => "CROSS JOIN",
            JoinKind::LeftAny => "LEFT ANY JOIN",
            JoinKind::InnerAny => "INNER ANY JOIN",
            JoinKind::LeftSemi => "LEFT SEMI JOIN",
            JoinKind::LeftAnti => "LEFT ANTI JOIN",
            JoinKind::LeftAsof => "ASOF LEFT JOIN",
            JoinKind::InnerAsof => "ASOF JOIN",
        };
        write!(f, " {kind} {}", join_.table)?;
        match &join_.on {
            None => {}
            Some(JoinOn::Expr(on)) => write!(f, " ON {on}")?,
            Some(JoinOn::Using(names)) => {
                let names: Vec<Name> = names.iter().map(|name| Name(name)).collect();
                f.write_str(" USING (")?;
                join(f, &names, ", ")?;
                f.write_str(")")?;
            }
        }
    }
    Ok(())
}

impl Display for TableRef {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        match &self.source {
            TableSource::Name(name) => {
                let names: Vec<Name> = name.split('.').map(Name).collect();
                join(f, &names, ".")?;
            }
            TableSource::Query(query) => write!(f, "({query})")?,
        }
        match &self.alias {
            Some(alias) => write!(f, " AS {}", Name(alias)),
            None => Ok(()),
        }
    }
}
