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
use crate::hogql::{Environment, parse_expr};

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

/// What is made from events, and how. It is read only for the sessions of the answer: for all of
/// the range it would take events of it all. The table of sessions has all but `$urls`, once its
/// counts are filled: see `migrations/clickhouse/0015_session_counts.sql`.
const FROM_EVENTS: [(&str, &str); 6] = [
    ("distinct_id", "argMax(distinct_id, timestamp)"),
    ("$pageview_count", "countIf(event = '$pageview')"),
    ("$autocapture_count", "countIf(event = '$autocapture')"),
    ("$screen_count", "countIf(event = '$screen')"),
    ("$num_uniq_urls", "uniqExact(properties.$current_url)"),
    ("$urls", "groupUniqArray(properties.$current_url)"),
];

/// What decides how sessions are found fastest.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Stored {
    /// The table of sessions can be read, and has counts.
    pub sessions: bool,
    pub counts: bool,
    /// Events show their persons as they are now.
    pub current_persons: bool,
}

impl Stored {
    pub(crate) fn of(environment: &Environment) -> Self {
        Self {
            sessions: environment.has_sessions,
            counts: environment.has_sessions && environment.has_session_counts,
            current_persons: environment.person_properties_current,
        }
    }
}

/// The part of the range with the first sessions of a list of the newest ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct NewestPart {
    /// Sessions whose value in the order is this or later.
    value: DateTime<Utc>,
    /// None of them has an event before.
    events: DateTime<Utc>,
}

/// So many of the newest sessions are looked at for some that have the events that are asked for,
/// before all are.
const LOOKS: [u32; 2] = [2_000, 20_000];

/// In a shorter range there is little to save.
const LONG: Duration = Duration::days(2);

/// A filter on persons, as one on their ids. To join each of millions of events with its person
/// takes much longer. Only for filters that no missing person and no missing property meets, or
/// events without a person would be lost.
fn of_persons(filter: &Value, rules: &Rules) -> Result<Option<Expr>> {
    let key = filter["key"].as_str().unwrap_or_default();
    let is_text = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    let has_values = match &filter["value"] {
        Value::Array(list) => !list.is_empty() && list.iter().all(is_text),
        value => is_text(value),
    };
    let is_safe = match filter["operator"].as_str() {
        Some("exact" | "icontains") => has_values,
        Some("is_set") => true,
        _ => false,
    };
    let is_own = !key.is_empty() && key != "distinct_id" && !key.starts_with("$virt_");
    if filter["type"] != "person" || !is_own || !is_safe {
        return Ok(None);
    }
    let persons = crate::hogql::build::select([field(["id"])])
        .from("persons")
        .filter(properties(filter, Scope::Person, rules)?);
    let persons = Expr::from(persons.build());
    Ok(Some(compare(CompareOp::In, field(["person_id"]), persons)))
}

pub(crate) struct Plan {
    /// With the id, the start and the end after the columns, if any of them comes later.
    pub query: Query,
    pub limit: u32,
    /// Rows before the page. A part of the range is asked for them too, to know how many it has.
    pub skip: u32,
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
    /// The time after which sessions begin, if there is one.
    fn after(&self, rules: &Rules) -> Result<Option<DateTime<Utc>>> {
        // Without any limit it would read everything there is.
        let default = if self.before.is_some() { "all" } else { "-1h" };
        match self.after.as_deref().unwrap_or(default) {
            "all" => Ok(None),
            after => time_of(after, &rules.clock).map(Some),
        }
    }

    fn before(&self, rules: &Rules) -> Result<DateTime<Utc>> {
        match self.before.as_deref() {
            Some(before) => time_of(before, &rules.clock),
            None => Ok(rules.clock.now + Duration::seconds(5)),
        }
    }

    /// The time that a list of the newest sessions is sorted by.
    fn newest_by(&self) -> Result<Option<&'static str>> {
        let order = match self.order_by.as_deref() {
            None => return Ok(Some("$start_timestamp")),
            Some([order]) => ordered(order)?,
            Some(_) => return Ok(None),
        };
        let ExprKind::Field(chain) = &order.expr.kind else {
            return Ok(None);
        };
        let times = ["$start_timestamp", "$end_timestamp"];
        let mut times = times.into_iter();
        let time = times.find(|time| chain.len() == 1 && chain[0] == *time);
        Ok(time.filter(|_| order.descending))
    }

    /// Whether only some sessions are wanted, by what their events are.
    fn asks_events(&self) -> bool {
        let has_event = self.event.as_ref().is_some_and(|name| !name.is_empty())
            || self.action_id.as_ref().is_some_and(|id| !id.is_null())
            || self
                .event_properties
                .as_ref()
                .is_some_and(|all| !is_empty(all));
        let lists = [&self.properties, &self.fixed_properties];
        let mut lists = lists.into_iter().flatten();
        has_event
            || self.person_id.is_some()
            || self.filter_test_accounts == Some(true)
            || lists.any(|filter| !sorted(filter).1.is_empty())
    }

    /// The newest sessions of the range, whatever their events are, and how many. `None` if the
    /// list has another order, or if all of it is found as fast.
    pub(crate) fn candidates(&self, rules: &Rules, stored: Stored) -> Result<Option<(Query, u32)>> {
        let mut has_groups = false;
        for column in &self.select {
            let text = code(column);
            let expr = parse_expr(text).map_err(|error| wrong("select", text, &error))?;
            has_groups |= has_aggregate(&expr);
        }
        let Some(by) = self.newest_by()? else {
            return Ok(None);
        };
        if has_groups || !stored.sessions || !self.asks_events() {
            return Ok(None);
        }
        let (after, before) = (self.after(rules)?, self.before(rules)?);
        if after.is_some_and(|after| before - after < LONG) {
            return Ok(None);
        }
        let start = || field(["$start_timestamp"]);
        let mut query = crate::hogql::build::select([field([by]), start()]).from("sessions");
        if let Some(after) = after {
            query = query.filter(compare(CompareOp::Gt, start(), after));
        }
        let limit = LOOKS[LOOKS.len() - 1];
        let query = query
            .filter(compare(CompareOp::Lt, start(), before))
            .order_by(field([by]), Order::Desc)
            .limit(limit);
        Ok(Some((query.build(), limit)))
    }

    /// Parts of the range to look at one after the other, from the rows of [`Self::candidates`].
    pub(crate) fn newest(&self, rows: &[Vec<Value>], rules: &Rules) -> Result<Vec<NewestPart>> {
        let (after, before) = (self.after(rules)?, self.before(rules)?);
        let time = |row: &[Value], place: usize| {
            let time = DateTime::parse_from_rfc3339(row.get(place)?.as_str()?);
            Some(time.ok()?.with_timezone(&Utc))
        };
        // The answer can have times without their microseconds.
        let second = Duration::seconds(1);
        let mut parts = vec![];
        for look in LOOKS.map(|look| look as usize) {
            // Those with the same time as the last one may not all be there, so the part begins
            // after it. If there are fewer, that is all of them.
            let (Some(first), Some(last)) = (rows.get(..look), rows.get(look - 1)) else {
                break;
            };
            let events = first.iter().map(|row| time(row, 1)).min().flatten();
            let (Some(value), Some(events)) = (time(last, 0), events) else {
                break;
            };
            let part = NewestPart {
                value: value + second,
                events: events - second,
            };
            // One session with a clock that is wrong can begin long ago.
            if after.is_none_or(|after| (before - part.events) * 2 < before - after) {
                parts.push(part);
            }
        }
        Ok(parts)
    }

    /// Whether a look at the next part can bring a whole page, after one that has only so many of
    /// the sessions. With a filter that few of them meet, or for a page far behind, it would only
    /// take time.
    pub(crate) fn is_worth_more(&self, found: usize) -> bool {
        let wanted = self.offset.unwrap_or(0) as usize + self.limit() as usize;
        let [first, second] = LOOKS.map(|look| look as usize);
        // It can have twice as many of them as the first one lets expect.
        wanted < second && found * (second / first) * 2 > wanted
    }

    fn limit(&self) -> u32 {
        self.limit.unwrap_or(100).clamp(1, 50_000)
    }

    pub(crate) fn plan(
        &self,
        test_accounts: &Value,
        rules: &Rules,
        stored: Stored,
        newest: Option<NewestPart>,
    ) -> Result<Plan> {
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
        // With one of these that is not stored, the table of sessions would not do for any column:
        // all events would be read, twice. So the sessions are sorted by their events alone, and the rest is read
        // for those that are first.
        let ranked = match &order_by[..] {
            [(order, descending)] if !grouped && !stored.counts => FROM_EVENTS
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
                let of_persons = match stored.current_persons {
                    true => of_persons(filter, rules)?,
                    false => None,
                };
                of_events.push(match of_persons {
                    Some(of_persons) => of_persons,
                    None => properties(filter, Scope::Event, rules)?,
                });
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

        let (after, before) = (self.after(rules)?, self.before(rules)?);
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
            if let Some(newest) = newest {
                with = with.filter(compare(
                    CompareOp::GtEq,
                    field(["timestamp"]),
                    newest.events,
                ));
            }
            let with = Expr::from(with.build());
            filters.push(compare(CompareOp::In, number_of("session_id"), with));
        }
        filters.extend(within("$start_timestamp"));
        if let (Some(newest), Some(by)) = (newest, self.newest_by()?) {
            // Not as a limit of the range: a session is also found by the time in its id, which
            // can be far from that of its events. With a narrower range it would be missing.
            let time = call("assumeNotNull", [field([by])]);
            filters.push(compare(CompareOp::GtEq, time, newest.value));
        }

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

        let limit = self.limit();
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
        for condition in conditions.iter_mut().filter(|_| !stored.counts) {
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
        let skip = match newest {
            Some(_) => std::mem::take(&mut offset),
            None => 0,
        };
        // One more, to know if there are more.
        let query = query
            .limit(skip.saturating_add(limit).saturating_add(1))
            .offset(offset);
        Ok(Plan {
            query: query.build(),
            limit,
            skip,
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
    fn only_filters_that_nobody_without_a_person_meets_become_ids() {
        let environment = Environment::new(app_core::ids::TeamId(1));
        let rules = Rules::new(&environment, Utc::now());
        let is_changed = |filter: Value| of_persons(&filter, &rules).unwrap().is_some();
        let filter = |key: &str, operator: &str, value: Value| json!({"type": "person", "key": key, "operator": operator, "value": value});
        assert!(is_changed(filter("plan", "exact", json!(["pro", "team"]))));
        assert!(is_changed(filter("plan", "icontains", json!("p"))));
        assert!(is_changed(filter("plan", "is_set", json!("is_set"))));
        for other in [
            filter("plan", "is_not", json!(["pro"])),
            filter("plan", "is_not_set", json!("is_not_set")),
            filter("plan", "not_icontains", json!("p")),
            filter("plan", "regex", json!(".*")),
            filter("plan", "exact", json!([null])),
            filter("plan", "exact", json!([])),
            filter("plan", "exact", json!("")),
            filter("$virt_initial_channel_type", "exact", json!("Direct")),
            filter("distinct_id", "exact", json!("a")),
            json!({"type": "event", "key": "plan", "operator": "exact", "value": "pro"}),
            json!({"type": "OR", "values": [filter("plan", "exact", json!("a"))]}),
        ] {
            assert!(!is_changed(other.clone()), "{other}");
        }
    }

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
    fn a_second_look_has_to_be_worth_it() {
        let page = |offset: u32, limit: u32| -> SessionsQuery {
            let query = json!({"select": ["session_id"], "offset": offset, "limit": limit});
            serde_json::from_value(query).unwrap()
        };
        // Of 2,000 sessions so many had the event: 20,000 can have twenty times as many.
        assert!(!page(0, 100).is_worth_more(0));
        assert!(!page(0, 100).is_worth_more(5));
        assert!(page(0, 100).is_worth_more(6));
        assert!(!page(5_000, 100).is_worth_more(160));
        assert!(page(5_000, 100).is_worth_more(600));
        // It has not as many sessions as are asked for.
        assert!(!page(20_000, 100).is_worth_more(2_000));
        assert!(!page(u32::MAX, 100).is_worth_more(2_000));
    }

    #[test]
    fn what_comes_later_finds_its_row() {
        let plan = Plan {
            query: select([null()]).build(),
            limit: 10,
            skip: 0,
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
            skip: 0,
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
