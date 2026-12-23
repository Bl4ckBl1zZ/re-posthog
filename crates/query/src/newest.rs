//! The newest events of a query, without reading all of them.
//!
//! `SELECT ... FROM events ORDER BY timestamp DESC LIMIT 100` is what people type first.
//! ClickHouse reads every column of every event for it: the table is sorted by day and then
//! by name, and events that are stored twice must count once. So this first looks for the ids
//! of the newest events, day by day into the past, with only the columns that this needs.
//! Then the query runs as it was written, for these events.

use std::collections::BTreeSet;

use chrono::{DateTime, Duration, Utc};
use chrono_tz::Tz;
use uuid::Uuid;

use crate::hogql::ast::{
    ArithmeticOp, Body, Call, Column, CompareOp, Constant, Expr, ExprKind, IntervalUnit, OrderBy,
    Query, Select, TableSource,
};
use crate::hogql::build::{and, call, compare, field, is_in};
use crate::hogql::{Options, is_aggregate};

/// How far back it looks before it reads all of the time range.
const DAYS: [i64; 3] = [1, 7, 30];
/// More ids than this are not sent back. Then the time of the oldest one is the only limit.
const MAX_IDS: usize = 1_000;
/// Pages further back than this are read as they are.
const MAX_ROWS: u64 = 100_000;

/// A query for the newest events, as it was written.
pub(crate) struct Newest {
    query: Query,
    /// What the query calls the table.
    table: String,
    /// With the ones that `OFFSET` leaves out.
    rows: u64,
    /// The time range of the query, as far as it is easy to see.
    from: Option<DateTime<Utc>>,
    to: DateTime<Utc>,
    options: Options,
}

/// An event that the query wants.
pub(crate) struct Found {
    pub id: Uuid,
    /// In microseconds.
    pub time: i64,
}

impl Newest {
    /// If it is a query whose answer is `rows` events in the order of their time, the last
    /// first. Everything else runs as it is.
    pub(crate) fn of(
        query: &Query,
        options: &Options,
        now: DateTime<Utc>,
        zone: Tz,
    ) -> Option<Self> {
        let Body::Select(select) = &query.body else {
            return None;
        };
        let from = select.from.as_ref()?;
        let TableSource::Name(name) = &from.table.source else {
            return None;
        };
        let is_plain = matches!(name.as_str(), "events" | "posthog.events")
            && query.with.is_empty()
            && query.limit_by.is_none()
            && from.joins.is_empty()
            && !select.distinct
            && select.array_join.is_none()
            && select.group_by.is_empty()
            && select.having.is_none()
            && select.qualify.is_none()
            && select.windows.is_empty();
        if !is_plain || select.columns.iter().any(|column| counts(&column.expr)) {
            return None;
        }
        let table = from
            .table
            .alias
            .clone()
            .unwrap_or_else(|| "events".to_owned());
        let mut query = query.clone();
        let Body::Select(select) = &query.body else {
            return None;
        };
        for order in &mut query.order_by {
            // `ORDER BY 1` is the first column. With `*` nobody knows which one that is.
            if let ExprKind::Constant(Constant::Int(place)) = order.expr.kind {
                let place = usize::try_from(place).ok()?.checked_sub(1)?;
                let before = select.columns.get(..=place)?;
                let is_star =
                    |column: &Column| matches!(column.expr.kind, ExprKind::Asterisk { .. });
                if before.iter().any(is_star) {
                    return None;
                }
                order.expr = before[place].expr.clone();
            }
        }
        let first = query.order_by.first()?;
        let changes = |expr: &Expr| asks_more_than_the_row(expr) || counts(expr);
        if !first.descending
            || !is_time(&first.expr, &table, &select.columns)
            || select.filter.iter().any(changes)
            || query.order_by.iter().any(|order| changes(&order.expr))
        {
            return None;
        }
        let number = |expr: &Option<Expr>| match expr.as_ref().map(|expr| &expr.kind) {
            None => Some(None),
            Some(ExprKind::Constant(Constant::Int(number))) => {
                u64::try_from(*number).ok().map(Some)
            }
            Some(_) => None,
        };
        let limit = number(&query.limit)?.unwrap_or(options.default_limit);
        // One more shows whether there are more.
        let rows = limit.min(options.max_limit) + 1 + number(&query.offset)?.unwrap_or(0);
        let mut found = Self {
            table,
            rows,
            from: None,
            to: now + Duration::hours(1),
            query: query.clone(),
            options: options.clone(),
        };
        if let Some(filter) = &select.filter {
            found.read_range(filter, now, zone);
        }
        (limit > 0 && rows <= MAX_ROWS).then_some(found)
    }

    /// How to compile the searches, and how to compile the query itself.
    pub(crate) fn options(&self) -> (Options, Options) {
        let search = Options {
            // A page may begin far behind.
            max_limit: self.rows,
            ..self.options.clone()
        };
        (search, self.options.clone())
    }

    /// Queries for the ids of the newest events, each with a longer time range. The first
    /// one with `rows` ids has the newest. The last one reads the whole range.
    pub(crate) fn searches(&self) -> Vec<Query> {
        let since = DAYS.iter().map(|days| self.to - Duration::days(*days));
        // It saves nothing if almost all is read anyway.
        let since = since.filter(|since| self.from.is_none_or(|from| *since > from));
        let mut all: Vec<Query> = since.map(|since| self.search(Some(since))).collect();
        all.push(self.search(None));
        all
    }

    pub(crate) fn rows(&self) -> usize {
        usize::try_from(self.rows).unwrap_or(usize::MAX)
    }

    fn own(&self, name: &str) -> Expr {
        field([self.table.as_str(), name])
    }

    fn search(&self, since: Option<DateTime<Utc>>) -> Query {
        let mut query = self.query.clone();
        let since = since.map(|since| compare(CompareOp::Gt, self.own("timestamp"), since));
        if let Body::Select(select) = &mut query.body {
            // Conditions can use the names of columns.
            let used = used_aliases(select, &query.order_by);
            select.columns.retain(|column| {
                column
                    .alias
                    .as_ref()
                    .is_some_and(|name| used.contains(name))
            });
            let time = call("toUnixTimestamp64Micro", [self.own("timestamp")]);
            select
                .columns
                .splice(0..0, [self.own("uuid").into(), time.into()]);
            select.filter = and_also(select.filter.take(), since);
        }
        query.limit = Some(i64::try_from(self.rows).unwrap_or(i64::MAX).into());
        query.offset = None;
        query
    }

    /// The query itself, which reads only the events that a search has found.
    pub(crate) fn of_found(&self, found: &[Found]) -> Query {
        let time = |micros| DateTime::from_timestamp_micros(micros);
        let times = || found.iter().map(|event| event.time);
        let mut limits: Vec<Expr> = Vec::new();
        for (op, micros) in [
            (CompareOp::GtEq, times().min()),
            (CompareOp::LtEq, times().max()),
        ] {
            if let Some(time) = micros.and_then(time) {
                limits.push(compare(op, self.own("timestamp"), time));
            }
        }
        if found.len() <= MAX_IDS {
            let ids = found.iter().map(|event| event.id.into());
            limits.push(is_in(self.own("uuid"), ids));
        }
        let mut query = self.query.clone();
        if let Body::Select(select) = &mut query.body {
            select.filter = and_also(select.filter.take(), Some(and(limits)));
        }
        query
    }

    /// Only to choose what to read first. A wrong range takes longer and changes nothing.
    fn read_range(&mut self, filter: &Expr, now: DateTime<Utc>, zone: Tz) {
        match &filter.kind {
            ExprKind::And(all) => all.iter().for_each(|one| self.read_range(one, now, zone)),
            ExprKind::Compare { op, left, right } => {
                let is_after = match op {
                    CompareOp::Gt | CompareOp::GtEq => true,
                    CompareOp::Lt | CompareOp::LtEq => false,
                    _ => return,
                };
                let is_own = |expr: &Expr| is_time(expr, &self.table, &[]);
                let (is_after, value) = match (is_own(left), is_own(right)) {
                    (true, false) => (is_after, right),
                    (false, true) => (!is_after, left),
                    _ => return,
                };
                let Some(time) = time_of(value, now, zone) else {
                    return;
                };
                match is_after {
                    true => self.from = Some(self.from.map_or(time, |from| from.max(time))),
                    false => self.to = self.to.min(time),
                }
            }
            _ => {}
        }
    }
}

fn and_also(filter: Option<Expr>, more: Option<Expr>) -> Option<Expr> {
    match (filter, more) {
        (Some(filter), Some(more)) => Some(and([filter, more])),
        (filter, more) => filter.or(more),
    }
}

/// Whether the value comes from more rows than its own: `count()` gives one row for all, and
/// the place of a row in a window depends on which others are read.
fn counts(expr: &Expr) -> bool {
    has(expr, &|expr| match &expr.kind {
        ExprKind::Call(Call { name, over, .. }) => over.is_some() || is_aggregate(name),
        _ => false,
    })
}

/// Whether a condition can give something else when it runs again, or takes long each time.
fn asks_more_than_the_row(expr: &Expr) -> bool {
    has(expr, &|expr| match &expr.kind {
        ExprKind::Subquery(_) => true,
        ExprKind::Call(call) => {
            let name = call.name.to_ascii_lowercase();
            name.starts_with("rand") || name.starts_with("generate")
        }
        _ => false,
    })
}

/// Whether `is` holds for a part of this expression. Those of subqueries do not count.
fn has(expr: &Expr, is: &dyn Fn(&Expr) -> bool) -> bool {
    fn below(expr: &mut Expr, is: &dyn Fn(&Expr) -> bool) -> bool {
        is(expr)
            || expr
                .children_mut()
                .into_iter()
                .any(|child| below(child, is))
    }
    below(&mut expr.clone(), is)
}

/// Whether it is the time of the event and nothing else, also by the name of a column.
fn is_time(expr: &Expr, table: &str, columns: &[Column]) -> bool {
    let ExprKind::Field(chain) = &expr.kind else {
        return false;
    };
    match chain.as_slice() {
        [own, name] if own == table => name == "timestamp",
        [name] => {
            let mut named = columns
                .iter()
                .filter(|column| column.alias.as_ref() == Some(name));
            match named.next_back() {
                // The name hides the column, and the column itself is meant in its own text.
                Some(column) => is_time(&column.expr, table, &[]),
                None => name == "timestamp",
            }
        }
        _ => false,
    }
}

/// The names of columns that conditions and the order need, also by each other.
fn used_aliases(select: &Select, order_by: &[OrderBy]) -> BTreeSet<String> {
    let mut used = BTreeSet::new();
    let mut open: Vec<&Expr> = select.filter.iter().collect();
    open.extend(order_by.iter().map(|order| &order.expr));
    while let Some(expr) = open.pop() {
        for column in &select.columns {
            let Some(alias) = &column.alias else { continue };
            let names_it = |expr: &Expr| matches!(&expr.kind, ExprKind::Field(chain) if chain.first() == Some(alias));
            if !used.contains(alias) && has(expr, &names_it) {
                used.insert(alias.clone());
                open.push(&column.expr);
            }
        }
    }
    used
}

fn time_of(expr: &Expr, now: DateTime<Utc>, zone: Tz) -> Option<DateTime<Utc>> {
    match &expr.kind {
        ExprKind::Constant(Constant::DateTime(time)) => Some(*time),
        ExprKind::Constant(Constant::String(text)) => crate::hogql::parse_time(text, zone),
        ExprKind::Call(call) if call.name.eq_ignore_ascii_case("now") && call.args.is_empty() => {
            Some(now)
        }
        ExprKind::Arithmetic {
            op: ArithmeticOp::Sub,
            left,
            right,
        } => {
            let ExprKind::Interval { value, unit } = &right.kind else {
                return None;
            };
            let ExprKind::Constant(Constant::Int(count)) = value.kind else {
                return None;
            };
            let one = match unit {
                IntervalUnit::Second => Duration::seconds(1),
                IntervalUnit::Minute => Duration::minutes(1),
                IntervalUnit::Hour => Duration::hours(1),
                IntervalUnit::Day => Duration::days(1),
                IntervalUnit::Week => Duration::weeks(1),
                IntervalUnit::Month => Duration::days(31),
                IntervalUnit::Quarter => Duration::days(92),
                IntervalUnit::Year => Duration::days(366),
            };
            let count = i32::try_from(count).ok()?;
            time_of(left, now, zone)?.checked_sub_signed(one * count)
        }
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::hogql::parse_query;

    fn newest(text: &str) -> Option<Newest> {
        let now = "2026-06-15T12:00:00Z".parse().unwrap();
        let query =
            parse_query(text).unwrap_or_else(|error| panic!("{text}: {}", error.describe(text)));
        Newest::of(&query, &Options::default(), now, chrono_tz::UTC)
    }

    #[test]
    fn knows_which_queries_want_the_newest_events() {
        for text in [
            "SELECT * FROM events ORDER BY timestamp DESC LIMIT 100",
            "SELECT * FROM events ORDER BY timestamp DESC",
            "SELECT event, person.properties.email FROM events WHERE event = 'a' ORDER BY timestamp DESC LIMIT 5 OFFSET 10",
            "SELECT e.event FROM events AS e WHERE e.properties.plan = 'pro' ORDER BY e.timestamp DESC, e.uuid LIMIT 5",
            "SELECT event, timestamp AS at FROM events ORDER BY at DESC LIMIT 5",
            "SELECT timestamp AS timestamp FROM events ORDER BY timestamp DESC LIMIT 5",
            "SELECT event, timestamp FROM events ORDER BY 2 DESC LIMIT 5",
            "SELECT upper(event), (SELECT 1) FROM posthog.events ORDER BY timestamp DESC LIMIT 5",
        ] {
            assert!(newest(text).is_some(), "{text}");
        }
        for text in [
            "SELECT event FROM events LIMIT 5",
            "SELECT event FROM events ORDER BY timestamp LIMIT 5",
            "SELECT event FROM events ORDER BY event, timestamp DESC LIMIT 5",
            "SELECT event FROM events ORDER BY toDate(timestamp) DESC LIMIT 5",
            "SELECT count() FROM events ORDER BY timestamp DESC LIMIT 1",
            "SELECT 1 + max(timestamp) FROM events ORDER BY timestamp DESC LIMIT 1",
            "SELECT event, count() FROM events GROUP BY event, timestamp ORDER BY timestamp DESC LIMIT 5",
            "SELECT DISTINCT event, timestamp FROM events ORDER BY timestamp DESC LIMIT 5",
            "SELECT event, row_number() OVER (ORDER BY timestamp) FROM events ORDER BY timestamp DESC LIMIT 5",
            "SELECT event FROM events ORDER BY timestamp DESC LIMIT 1 BY event LIMIT 5",
            "SELECT event FROM events ORDER BY timestamp DESC LIMIT 0",
            "SELECT event FROM events ORDER BY timestamp DESC LIMIT 5 OFFSET 100000",
            "SELECT created_at AS timestamp FROM events ORDER BY timestamp DESC LIMIT 5",
            "SELECT *, timestamp FROM events ORDER BY 2 DESC LIMIT 5",
            "SELECT event FROM events WHERE rand() % 2 = 0 ORDER BY timestamp DESC LIMIT 5",
            "SELECT event FROM events WHERE person_id IN (SELECT id FROM persons) ORDER BY timestamp DESC LIMIT 5",
            "SELECT event FROM events AS e JOIN persons AS p ON p.id = e.person_id ORDER BY e.timestamp DESC LIMIT 5",
            "SELECT event FROM events ARRAY JOIN [1, 2] AS n ORDER BY timestamp DESC LIMIT 5",
            "WITH events AS (SELECT 1 AS timestamp) SELECT timestamp FROM events ORDER BY timestamp DESC LIMIT 5",
            "SELECT $start_timestamp AS timestamp FROM sessions ORDER BY timestamp DESC LIMIT 5",
            "SELECT event FROM events UNION ALL SELECT event FROM events ORDER BY timestamp DESC LIMIT 5",
        ] {
            assert!(newest(text).is_none(), "{text}");
        }
    }

    #[test]
    fn looks_into_the_past_from_the_end_of_the_range() {
        let searches = |filter: &str| {
            let text =
                format!("SELECT event FROM events WHERE {filter} ORDER BY timestamp DESC LIMIT 5");
            newest(&text).unwrap().searches().len()
        };
        assert_eq!(searches("event = 'a'"), 4);
        assert_eq!(searches("timestamp > now() - INTERVAL 14 DAY"), 3);
        assert_eq!(searches("timestamp > now() - INTERVAL 1 HOUR"), 1);
        assert_eq!(
            searches("timestamp > '2026-01-01' AND timestamp < '2026-01-05'"),
            2
        );
        let old =
            newest("SELECT 1 FROM events WHERE '2024-02-01' > timestamp ORDER BY timestamp DESC")
                .unwrap();
        assert_eq!(old.to.to_rfc3339(), "2024-02-01T00:00:00+00:00");
        // `OFFSET` counts, and one more row says whether there are more.
        let page =
            newest("SELECT 1 FROM events ORDER BY timestamp DESC LIMIT 5 OFFSET 20").unwrap();
        assert_eq!(page.rows(), 26);
    }

    #[test]
    fn a_search_has_only_the_columns_that_it_needs() {
        let text = "SELECT properties, properties.plan AS plan, upper(plan) AS big, elements_chain AS chain \
            FROM events WHERE big = 'PRO' ORDER BY timestamp DESC LIMIT 5";
        let search = newest(text).unwrap().searches().remove(0);
        let Body::Select(select) = search.body else {
            panic!()
        };
        let names: Vec<String> = select.columns.iter().skip(2).map(Column::name).collect();
        assert_eq!(names, ["plan", "big"]);
    }
}
