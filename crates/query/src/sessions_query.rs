//! `SessionsQuery`: the list of sessions in the web app.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::Value;

use crate::events_query::{code, has_aggregate, ordered, time_of, wrong};
use crate::filters::{Rules, Scope, is_empty, properties, unplaced};
use crate::hogql::ast::{Column, CompareOp, Expr, ExprKind, Query};
use crate::hogql::build::*;
use crate::hogql::error::{Error, Result, Span};
use crate::hogql::parse_expr;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionsQuery {
    select: Vec<String>,
    r#where: Option<Vec<String>>,
    order_by: Option<Vec<String>>,
    /// Filters of type `session`, and others for sessions that have such an event.
    properties: Option<Value>,
    fixed_properties: Option<Value>,
    /// Always filters of events.
    event_properties: Option<Value>,
    filter_test_accounts: Option<bool>,
    event: Option<String>,
    action_id: Option<Value>,
    person_id: Option<String>,
    after: Option<String>,
    before: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

/// What the table of sessions does not have, and how to make it from events. It is read
/// only for the sessions of the answer: for all of the range it would take events of it all.
const FROM_EVENTS: [(&str, &str); 6] = [
    ("distinct_id", "argMax(distinct_id, timestamp)"),
    ("$pageview_count", "countIf(event = '$pageview')"),
    ("$autocapture_count", "countIf(event = '$autocapture')"),
    ("$screen_count", "countIf(event = '$screen')"),
    ("$num_uniq_urls", "uniqExact(properties.$current_url)"),
    ("$urls", "groupUniqArray(properties.$current_url)"),
];

pub(crate) struct Plan {
    /// With the id, the start and the end after the columns, if any of them comes later.
    pub query: Query,
    pub limit: u32,
    /// As written in `select`.
    pub columns: Vec<String>,
    /// Places in the row, and what belongs there.
    later: Vec<(usize, &'static str)>,
    /// If the rows come in no order, since what they are sorted by comes later: the place of it in
    /// the row, and whether the largest is first. The number of the session is after it, which is
    /// the order of sessions with the same value.
    pub sorted_by: Option<(usize, bool)>,
}

/// What a session has, as an aggregate of its events, if the expression has nothing else in it.
fn from_events(expr: &Expr) -> Result<Option<Expr>> {
    let (mut is_known, mut has_others) = (false, false);
    let mut expr = expr.clone();
    expr.visit_mut(&mut |expr| {
        if let ExprKind::Field(chain) = &expr.kind {
            let own = FROM_EVENTS.iter();
            let mut own = own.filter(|(name, _)| chain.len() == 1 && chain[0] == *name);
            match own.next() {
                Some((_, code)) => {
                    *expr = unplaced(parse_expr(code)?)?;
                    is_known = true;
                }
                None => has_others = true,
            }
        }
        Ok(())
    })?;
    Ok((is_known && !has_others).then_some(expr))
}

/// A session as a number. Millions of ids as text would need most of the memory of a query.
fn number_of(id: &'static str) -> Expr {
    call("cityHash64", [field([id])])
}

/// For sorting: numbers, or text.
fn order_of(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a.as_str(), b.as_str()) {
        (Some(a), Some(b)) => a.cmp(b),
        _ => {
            let number = |value: &Value| value.as_f64().unwrap_or(f64::NEG_INFINITY);
            number(a).total_cmp(&number(b))
        }
    }
}

/// The filters on sessions, and those on their events.
fn sorted(filter: &Value) -> (Vec<&Value>, Vec<&Value>) {
    fn is_of_session(filter: &Value) -> bool {
        match filter.get("values") {
            Some(Value::Array(items)) => items.iter().all(is_of_session),
            _ => matches!(filter["type"].as_str(), Some("session" | "hogql")),
        }
    }
    let list = match filter {
        Value::Array(items) => items.iter().collect(),
        other => vec![other],
    };
    let list = list.into_iter().filter(|item| !is_empty(item));
    list.partition(|item| is_of_session(item))
}

impl SessionsQuery {
    pub(crate) fn plan(&self, test_accounts: &Value, rules: &Rules) -> Result<Plan> {
        let clock = &rules.clock;
        if self.select.is_empty() {
            return Err(Error::new("`select` has no columns.", Span::default()));
        }
        let mut order_by = vec![];
        for text in self.order_by.iter().flatten() {
            let order = ordered(text)?;
            order_by.push((unplaced(order.expr)?, order.descending));
        }
        let is_name = |expr: &Expr, name: &str| matches!(&expr.kind, ExprKind::Field(chain) if chain.len() == 1 && chain[0] == name);
        let mut select = vec![];
        for column in &self.select {
            let text = code(column);
            let expr = parse_expr(text).map_err(|error| wrong("select", text, &error))?;
            select.push(unplaced(expr)?);
        }
        let aggregates: Vec<bool> = select.iter().map(has_aggregate).collect();
        let grouped = aggregates.contains(&true);
        // With one of these, the table of sessions would not do for any column: all events would
        // be read, twice. So the sessions are sorted by their events alone, and the rest is read
        // for those that are first.
        let ranked = match &order_by[..] {
            [(order, descending)] if !grouped => FROM_EVENTS
                .iter()
                .find(|(name, _)| *name != "$urls" && is_name(order, name))
                .map(|(name, code)| (*name, *code, *descending)),
            _ => None,
        };
        let mut later = vec![];
        for (place, expr) in select.iter_mut().enumerate() {
            for (name, _) in FROM_EVENTS {
                let is_needed = grouped
                    || ranked.is_none() && order_by.iter().any(|(order, _)| is_name(order, name));
                if is_name(expr, name) && !is_needed {
                    later.push((place, name));
                }
            }
        }
        for (place, _) in &later {
            select[*place] = null();
        }

        let mut filters = vec![];
        for text in self.r#where.iter().flatten() {
            let filter = parse_expr(text).map_err(|error| wrong("where", text, &error))?;
            filters.push(unplaced(filter)?);
        }
        let mut of_events = vec![];
        let test_accounts = (self.filter_test_accounts == Some(true)).then_some(test_accounts);
        let all = [self.properties.as_ref(), self.fixed_properties.as_ref()];
        for filter in all.into_iter().chain([test_accounts]).flatten() {
            let (sessions, events) = sorted(filter);
            for filter in sessions {
                filters.push(properties(filter, Scope::Session, rules)?);
            }
            for filter in events {
                of_events.push(properties(filter, Scope::Event, rules)?);
            }
        }
        if let Some(filter) = self.event_properties.as_ref().filter(|all| !is_empty(all)) {
            of_events.push(properties(filter, Scope::Event, rules)?);
        }
        if let Some(name) = self.event.as_deref().filter(|name| !name.is_empty()) {
            of_events.push(eq(field(["event"]), name));
        }
        if let Some(id) = self.action_id.as_ref().filter(|id| !id.is_null()) {
            let number = id.as_i64().or_else(|| id.as_str()?.parse().ok());
            let number = number
                .ok_or_else(|| Error::new("`actionId` must be a number.", Span::default()))?;
            of_events.push(call("matchesAction", [number.into()]));
        }
        if let Some(id) = &self.person_id {
            let id: uuid::Uuid = id.parse().map_err(|_| {
                Error::new("`personId` must be the uuid of a person.", Span::default())
            })?;
            of_events.push(eq(field(["person_id"]), id));
        }

        let before = match self.before.as_deref() {
            Some(before) => time_of(before, clock)?,
            None => clock.now + Duration::seconds(5),
        };
        // Without any limit it would read everything there is.
        let default = if self.before.is_some() { "all" } else { "-1h" };
        let after = match self.after.as_deref().unwrap_or(default) {
            "all" => None,
            after => Some(time_of(after, clock)?),
        };
        let since = |column: &'static str| {
            after.map(|after| compare(CompareOp::Gt, field([column]), after))
        };
        let within = |column: &'static str| {
            let after = since(column);
            let before = compare(CompareOp::Lt, field([column]), before);
            after.into_iter().chain([before])
        };
        if !of_events.is_empty() {
            let mut with = crate::hogql::build::select([number_of("$session_id")])
                .distinct()
                .from("events");
            for condition in within("timestamp").chain(of_events) {
                with = with.filter(condition);
            }
            let with = Expr::from(with.build());
            filters.push(compare(CompareOp::In, number_of("session_id"), with));
        }
        filters.extend(within("$start_timestamp"));

        if self.order_by.is_none() {
            let first = aggregates.iter().position(|aggregate| *aggregate);
            order_by.push(match first {
                Some(first) => (select[first].clone(), true),
                None => (field(["$start_timestamp"]), true),
            });
        }
        // Sessions with the same value must not change places between pages.
        if let Some((_, descending)) = order_by.first().filter(|_| !grouped) {
            let descending = *descending;
            order_by.push((field(["session_id"]), descending));
        }

        let limit = self.limit.unwrap_or(100).clamp(1, 50_000);
        let (mut conditions, having): (Vec<Expr>, Vec<Expr>) = filters
            .into_iter()
            .partition(|filter| !has_aggregate(filter));
        // Sessions that start later have no event before.
        let by_events = || {
            let query = crate::hogql::build::select([number_of("$session_id")]).from("events");
            let query = since("timestamp")
                .into_iter()
                .fold(query, |query, since| query.filter(since));
            query.group_by([number_of("$session_id")])
        };
        for condition in &mut conditions {
            if let Some(of_events) = from_events(condition)? {
                let found = Expr::from(by_events().having(of_events).build());
                *condition = compare(CompareOp::In, number_of("session_id"), found);
            }
        }
        let mut offset = self.offset.unwrap_or(0);
        if let Some((_, code, descending)) = ranked {
            let mut among = crate::hogql::build::select([number_of("session_id")]).from("sessions");
            for condition in conditions {
                among = among.filter(condition);
            }
            let among = Expr::from(among.build());
            let order = if descending { Order::Desc } else { Order::Asc };
            let first = by_events()
                .filter(compare(CompareOp::In, number_of("$session_id"), among))
                .order_by(unplaced(parse_expr(code)?)?, order)
                .order_by(number_of("$session_id"), order)
                .limit(limit + 1)
                .offset(offset);
            let first = Expr::from(first.build());
            conditions = vec![compare(CompareOp::In, number_of("session_id"), first)];
            conditions.extend(within("$start_timestamp"));
            order_by.clear();
            offset = 0;
        }
        let keys = select.iter().zip(&aggregates);
        let keys = keys.filter(|(_, aggregate)| !**aggregate);
        let keys: Vec<Expr> = keys.map(|(expr, _)| expr.clone()).collect();
        let mut sorted_by = None;
        if !later.is_empty() || ranked.is_some() {
            let names = ["session_id", "$start_timestamp", "$end_timestamp"];
            select.extend(names.map(|name| field([name])));
            if let Some((name, _, descending)) = ranked {
                sorted_by = Some((select.len(), descending));
                later.push((select.len(), name));
                select.push(null());
                select.push(number_of("session_id"));
            }
        }
        let mut query =
            crate::hogql::build::select(select.into_iter().map(Column::from)).from("sessions");
        for condition in conditions {
            query = query.filter(condition);
        }
        if grouped {
            query = query.group_by(keys);
        }
        if !having.is_empty() {
            query = query.having(and(having));
        }
        for (expr, descending) in order_by {
            let order = if descending { Order::Desc } else { Order::Asc };
            query = query.order_by(expr, order);
        }
        // One more, to know if there are more.
        let query = query.limit(limit + 1).offset(offset);
        Ok(Plan {
            query: query.build(),
            limit,
            columns: self.select.clone(),
            later,
            sorted_by,
        })
    }
}

impl Plan {
    /// Reads what comes later for these rows. `None` if there is nothing.
    pub(crate) fn query_later(&self, rows: &[Vec<Value>]) -> Result<Option<Query>> {
        if self.later.is_empty() || rows.is_empty() {
            return Ok(None);
        }
        let width = self.columns.len();
        let ids = rows.iter().filter_map(|row| row.get(width)?.as_str());
        let ids: Vec<Expr> = ids.map(Expr::from).collect();
        let times = |place: usize| {
            let texts = rows.iter().filter_map(move |row| row.get(place)?.as_str());
            let times = texts.filter_map(|text| DateTime::parse_from_rfc3339(text).ok());
            times.map(|time| time.with_timezone(&Utc))
        };
        let mut select = vec![field(["$session_id"])];
        for (_, name) in &self.later {
            let code = FROM_EVENTS.iter().find(|(other, _)| other == name);
            select.push(parse_expr(code.map_or("NULL", |(_, code)| code))?);
        }
        let limit = u32::try_from(ids.len()).unwrap_or(u32::MAX);
        let mut query = crate::hogql::build::select(select)
            .from("events")
            .filter(is_in(field(["$session_id"]), ids));
        if let Some(first) = times(width + 1).min() {
            query = query.filter(compare(CompareOp::GtEq, field(["timestamp"]), first));
        }
        if let Some(last) = times(width + 2).max() {
            // The answer can have the time without its microseconds.
            let last = last + Duration::seconds(1);
            query = query.filter(compare(CompareOp::Lt, field(["timestamp"]), last));
        }
        let query = query.group_by([field(["$session_id"])]).limit(limit);
        Ok(Some(query.build()))
    }

    /// Puts it into the rows, and takes away what only this needed.
    pub(crate) fn fill(&self, rows: &mut [Vec<Value>], found: Vec<Vec<Value>>) {
        let width = self.columns.len();
        let mut by_id: HashMap<String, Vec<Value>> = found
            .into_iter()
            .filter_map(|mut row| {
                let values = row.split_off(1.min(row.len()));
                Some((row.first()?.as_str()?.to_owned(), values))
            })
            .collect();
        for row in rows.iter_mut() {
            let id = row.get(width).and_then(Value::as_str);
            let values = id.and_then(|id| by_id.remove(id)).unwrap_or_default();
            let mut values = values.into_iter();
            for (place, _) in &self.later {
                row[*place] = values.next().unwrap_or(Value::Null);
            }
        }
        if let Some((place, descending)) = self.sorted_by {
            rows.sort_by(|a, b| {
                let number = |row: &[Value]| match row.get(place + 1) {
                    Some(Value::String(text)) => text.parse().ok(),
                    number => number.and_then(Value::as_u64),
                };
                let order = order_of(&a[place], &b[place]).then_with(|| number(a).cmp(&number(b)));
                if descending { order.reverse() } else { order }
            });
        }
        for row in rows {
            row.truncate(width);
        }
    }

    /// The types too, where they were not known yet.
    pub(crate) fn fill_types(&self, types: &mut Vec<String>, found: &[String]) {
        for ((place, _), of) in self.later.iter().zip(found.iter().skip(1)) {
            if let Some(kind) = types.get_mut(*place) {
                kind.clone_from(of);
            }
        }
        types.truncate(self.columns.len());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn filters_go_to_their_table() {
        let session = json!({"type": "session", "key": "$is_bounce", "value": true});
        let event = json!({"type": "event", "key": "$browser", "value": "Chrome"});
        let mixed = json!({"type": "OR", "values": [session, event]});
        let both = json!({"type": "OR", "values": [session, session]});
        let all = json!([session, event, mixed, both, {}]);
        let (sessions, events) = sorted(&all);
        assert_eq!(sessions, [&session, &both]);
        assert_eq!(events, [&event, &mixed]);
    }

    #[test]
    fn what_comes_later_finds_its_row() {
        let plan = Plan {
            query: select([null()]).build(),
            limit: 10,
            columns: vec!["$pageview_count".into(), "session_id".into()],
            later: vec![(0, "$pageview_count")],
            sorted_by: None,
        };
        let row = |id: &str| vec![Value::Null, json!(id), json!(id), json!("x"), json!("y")];
        let mut rows = vec![row("a"), row("b")];
        plan.fill(&mut rows, vec![vec![json!("b"), json!(3)]]);
        let expected = [[Value::Null, json!("a")], [json!(3), json!("b")]];
        assert_eq!(rows, expected);
    }

    #[test]
    fn what_comes_later_can_sort_the_rows() {
        let plan = |descending| Plan {
            query: select([null()]).build(),
            limit: 10,
            columns: vec!["session_id".into()],
            later: vec![(4, "$pageview_count")],
            sorted_by: Some((4, descending)),
        };
        let row = |id: &str, number: Value| {
            vec![
                json!(id),
                json!(id),
                json!("x"),
                json!("y"),
                Value::Null,
                number,
            ]
        };
        let found = || [("a", 3), ("b", 12), ("c", 3)].map(|(id, n)| vec![json!(id), json!(n)]);
        for (descending, expected) in [(true, ["b", "c", "a"]), (false, ["a", "c", "b"])] {
            let numbers = [json!(9), json!("7"), json!("10")];
            let mut rows = vec![];
            for (id, number) in ["a", "b", "c"].into_iter().zip(numbers) {
                rows.push(row(id, number));
            }
            plan(descending).fill(&mut rows, found().to_vec());
            assert_eq!(rows, expected.map(|id| [json!(id)]));
        }
    }

    #[test]
    fn only_what_events_alone_say_is_asked_of_them() {
        let expr = |text: &str| unplaced(parse_expr(text).unwrap()).unwrap();
        let made = |text: &str| {
            from_events(&expr(text))
                .unwrap()
                .map(|made| format!("{made:?}"))
        };
        let counted = "countIf(event = '$pageview') > 5 OR countIf(event = '$screen') = 1";
        let asked = "$pageview_count > 5 OR $screen_count = 1";
        assert_eq!(made(asked), Some(format!("{:?}", expr(counted))));
        assert_eq!(made("$pageview_count > 5 AND $session_duration > 1"), None);
        assert_eq!(made("$session_duration > 1"), None);
    }
}
