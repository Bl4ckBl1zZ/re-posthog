//! `EventsQuery`: the list of events in the web app.

use app_core::json::{Room, too_large};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::dates::Clock;
use crate::filters::{Rules, Scope, properties, unplaced};
use crate::hogql::ast::{Call, Column, CompareOp, Expr, ExprKind, OrderBy, Query};
use crate::hogql::build::*;
use crate::hogql::error::{Error, Result, Span};
use crate::hogql::{is_aggregate, parse_expr, parse_order_by};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EventsQuery {
    select: Vec<String>,
    r#where: Option<Vec<String>>,
    order_by: Option<Vec<String>>,
    event: Option<String>,
    events: Option<Vec<String>>,
    properties: Option<Value>,
    fixed_properties: Option<Value>,
    filter_test_accounts: Option<bool>,
    person_id: Option<String>,
    action_id: Option<Value>,
    action_steps: Option<Value>,
    source: Option<Value>,
    after: Option<String>,
    before: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

const STAR: [&str; 8] = [
    "uuid",
    "event",
    "properties",
    "timestamp",
    "distinct_id",
    "elements_chain",
    "created_at",
    "person_mode",
];

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Plain,
    Star,
    Person,
    PersonName,
}

/// How far back the newest events are looked for before all of the range is read.
const NEWEST: [Duration; 2] = [Duration::days(1), Duration::days(7)];

pub(crate) struct Plan {
    /// The last one gives the answer. One before it does too if it gives a full page:
    /// these read only the newest days, and the newest events come first.
    pub queries: Vec<Query>,
    pub limit: u32,
    /// As written in `select`.
    pub columns: Vec<String>,
    shapes: Vec<Shape>,
}

pub(crate) fn wrong(field: &str, text: &str, error: &Error) -> Error {
    Error {
        message: format!("In `{field}`, `{text}`: {}", error.message),
        span: Span::default(),
        suggestion: error.suggestion.clone(),
    }
}

/// `count() -- Total` has a title after the dashes.
pub(crate) fn code(column: &str) -> &str {
    column.split("--").next().unwrap_or_default().trim()
}

pub(crate) fn has_aggregate(expr: &Expr) -> bool {
    let mut found = false;
    let _ = expr.clone().visit_mut(&mut |expr| {
        if let ExprKind::Call(Call {
            name, over: None, ..
        }) = &expr.kind
        {
            found |= is_aggregate(name);
        }
        Ok(())
    });
    found
}

/// One of `orderBy`: an expression, perhaps with a title, and a direction.
pub(crate) fn ordered(text: &str) -> Result<OrderBy> {
    parse_order_by(&match text.split_once("--") {
        // The direction comes after the title.
        Some((code, title)) => {
            let descending = title.trim_end().to_ascii_uppercase().ends_with(" DESC");
            format!("{code} {}", if descending { "DESC" } else { "" })
        }
        None => text.to_owned(),
    })
    .map_err(|error| wrong("orderBy", text, &error))
}

/// The time in a [`boundary`].
pub(crate) fn time_of(text: &str, clock: &Clock) -> Result<DateTime<Utc>> {
    let time = text.split_once('|').map_or(text, |(time, _)| time);
    let bad = || Error::new(format!("`{text}` is not a date."), Span::default());
    let (parsed, _) = clock.parse(time).ok_or_else(bad)?;
    // As in PostHog, `dStart` is midnight, and `-1d` this time yesterday.
    let time = match time.trim() {
        text if text.ends_with("Start") => clock.start_of_day(parsed),
        text if text.ends_with("End") => clock.end_of_day(parsed),
        _ => Some(parsed),
    };
    time.ok_or_else(bad)
}

/// A time, or `time|uuid` from the last row of the page before.
fn boundary(text: &str, op: CompareOp, clock: &Clock) -> Result<Expr> {
    let time = time_of(text, clock)?;
    let timestamp = || field(["timestamp"]);
    let Some((_, id)) = text.split_once('|') else {
        return Ok(compare(op, timestamp(), time));
    };
    let bad = |_| Error::new(format!("`{text}` is not a date."), Span::default());
    let id: uuid::Uuid = id.parse().map_err(bad)?;
    let reached = match op {
        CompareOp::Lt => CompareOp::LtEq,
        _ => CompareOp::GtEq,
    };
    Ok(and([
        // Says the same again, in a way that the index can use.
        compare(reached, timestamp(), time),
        or([
            compare(op, timestamp(), time),
            and([eq(timestamp(), time), compare(op, field(["uuid"]), id)]),
        ]),
    ]))
}

impl EventsQuery {
    pub(crate) fn plan(&self, test_accounts: &Value, rules: &Rules) -> Result<Plan> {
        let clock = &rules.clock;
        for (given, name) in [
            (self.action_steps.is_some(), "actionSteps"),
            (self.source.is_some(), "source"),
        ] {
            if given {
                let message = format!("`{name}` is not supported in an EventsQuery.");
                return Err(Error::new(message, Span::default()));
            }
        }
        if self.select.is_empty() {
            return Err(Error::new("`select` has no columns.", Span::default()));
        }
        let person_name = || {
            let mut names: Vec<Expr> = rules
                .person_names
                .iter()
                .map(|name| call("toString", [person_property(name)]))
                .map(|name| call("nullIf", [name, "".into()]))
                .collect();
            names.push(field(["distinct_id"]));
            call("coalesce", names)
        };
        let mut shapes = Vec::new();
        let mut select: Vec<Expr> = Vec::new();
        for column in &self.select {
            let (shape, expr) = match code(column) {
                "*" => (Shape::Star, tuple(STAR.map(|name| field([name])))),
                "person" => {
                    let person = |name| field(["person", name]);
                    let columns = [
                        person("id"),
                        person("properties"),
                        person("created_at"),
                        field(["distinct_id"]),
                    ];
                    (Shape::Person, tuple(columns))
                }
                "person_display_name" => {
                    let columns = [person_name(), field(["person_id"]), field(["distinct_id"])];
                    (Shape::PersonName, tuple(columns))
                }
                text => {
                    let expr = parse_expr(text).map_err(|error| wrong("select", text, &error))?;
                    (Shape::Plain, unplaced(expr)?)
                }
            };
            shapes.push(shape);
            select.push(expr);
        }
        let mut filters = Vec::new();
        for text in self.r#where.iter().flatten() {
            let filter = parse_expr(text).map_err(|error| wrong("where", text, &error))?;
            filters.push(unplaced(filter)?);
        }
        for filter in [&self.properties, &self.fixed_properties]
            .into_iter()
            .flatten()
        {
            filters.push(properties(filter, Scope::Event, rules)?);
        }
        if self.filter_test_accounts == Some(true) {
            filters.push(properties(test_accounts, Scope::Event, rules)?);
        }
        if let Some(id) = self.action_id.as_ref().filter(|id| !id.is_null()) {
            let number = id.as_i64().or_else(|| id.as_str()?.parse().ok());
            let number = number
                .ok_or_else(|| Error::new("`actionId` must be a number.", Span::default()))?;
            filters.push(call("matchesAction", [number.into()]));
        }
        let names = self.event.iter().chain(self.events.iter().flatten());
        let names = names
            .filter(|name| !name.is_empty())
            .map(|name| name.as_str().into());
        let names: Vec<Expr> = names.collect();
        if !names.is_empty() {
            filters.push(is_in(field(["event"]), names));
        }
        if let Some(id) = &self.person_id {
            let id: uuid::Uuid = id.parse().map_err(|_| {
                Error::new("`personId` must be the uuid of a person.", Span::default())
            })?;
            filters.push(eq(field(["person_id"]), id));
        }
        let soon: DateTime<Utc> = clock.now + Duration::seconds(5);
        filters.push(match self.before.as_deref() {
            Some(before) => boundary(before, CompareOp::Lt, clock)?,
            None => compare(CompareOp::Lt, field(["timestamp"]), soon),
        });
        match self.after.as_deref().unwrap_or("-24h") {
            "all" => {}
            after => filters.push(boundary(after, CompareOp::Gt, clock)?),
        }
        let aggregates: Vec<bool> = select.iter().map(has_aggregate).collect();
        let grouped = aggregates.contains(&true);

        let mut order_by = Vec::new();
        if let Some(texts) = &self.order_by {
            for text in texts {
                let mut order = ordered(text)?;
                if matches!(&order.expr.kind, ExprKind::Field(chain) if chain == &["person_display_name"])
                {
                    order.expr = person_name();
                }
                order_by.push((unplaced(order.expr)?, order.descending));
            }
        } else {
            let first = aggregates.iter().position(|aggregate| *aggregate);
            let codes: Vec<&str> = self.select.iter().map(|column| code(column)).collect();
            let default = match first {
                Some(first) => {
                    let count = codes.iter().position(|code| *code == "count()");
                    (select[count.unwrap_or(first)].clone(), true)
                }
                None if codes.contains(&"timestamp") || shapes[0] == Shape::Star => {
                    (field(["timestamp"]), true)
                }
                None if shapes[0] == Shape::Plain => (select[0].clone(), false),
                None => (field(["timestamp"]), true),
            };
            order_by.push(default);
        }
        // Events with the same value must not change places between pages.
        if let Some((_, descending)) = order_by.first().filter(|_| !grouped) {
            let descending = *descending;
            order_by.push((field(["uuid"]), descending));
        }

        let is_newest_first = !grouped
            && order_by.first().is_some_and(|(expr, descending)| {
                *descending
                    && matches!(&expr.kind, ExprKind::Field(chain) if chain == &["timestamp"])
            });

        let limit = self.limit.unwrap_or(100).clamp(1, 50_000);
        let offset = self.offset.unwrap_or(0);
        let (conditions, having): (Vec<Expr>, Vec<Expr>) = filters
            .into_iter()
            .partition(|filter| !has_aggregate(filter));
        let keys = select
            .iter()
            .zip(&aggregates)
            .filter(|(_, aggregate)| !**aggregate);
        let keys: Vec<Expr> = keys.map(|(expr, _)| expr.clone()).collect();
        let mut query =
            crate::hogql::build::select(select.into_iter().map(Column::from)).from("events");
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
        let mut queries = Vec::new();
        // The events of one person are found by an index, and are few.
        if is_newest_first && self.person_id.is_none() {
            let end = match self.before.as_deref() {
                Some(before) => time_of(before, clock)?,
                None => soon,
            };
            let start = match self.after.as_deref().unwrap_or("-24h") {
                "all" => DateTime::<Utc>::MIN_UTC,
                after => time_of(after, clock)?,
            };
            for days in NEWEST {
                // Else it saves too little.
                if let Some(since) = end.checked_sub_signed(days)
                    && end.signed_duration_since(start) >= days * 4
                {
                    let newest = compare(CompareOp::Gt, field(["timestamp"]), since);
                    let newest = query.clone().filter(newest);
                    queries.push(newest.limit(limit + 1).offset(offset).build());
                }
            }
        }
        // One more, to know if there are more.
        queries.push(query.limit(limit + 1).offset(offset).build());
        Ok(Plan {
            queries,
            limit,
            columns: self.select.clone(),
            shapes,
        })
    }
}

fn read_json(value: Value, room: &mut Room) -> Value {
    match value {
        Value::String(text) if !room.takes(&text) => too_large(),
        Value::String(text) => serde_json::from_str(&text).unwrap_or(Value::Object(Map::new())),
        other => other,
    }
}

impl Plan {
    /// Gives `*` and persons their names back.
    pub(crate) fn shape(&self, rows: &mut [Vec<Value>], team: i64) {
        let mut room = Room::default();
        for row in rows {
            for (value, shape) in row.iter_mut().zip(&self.shapes) {
                let Value::Array(parts) = value else { continue };
                if *shape == Shape::Plain {
                    continue;
                }
                let mut parts = std::mem::take(parts).into_iter();
                let mut next = || parts.next().unwrap_or(Value::Null);
                *value = match shape {
                    Shape::Star => {
                        let mut event = Map::new();
                        for name in STAR {
                            let part = match name {
                                "properties" => read_json(next(), &mut room),
                                _ => next(),
                            };
                            event.insert(name.to_owned(), part);
                        }
                        event.insert("team_id".to_owned(), team.into());
                        Value::Object(event)
                    }
                    Shape::Person => json!({
                        "uuid": next(), "properties": read_json(next(), &mut room),
                        "created_at": next(), "distinct_id": next(),
                    }),
                    _ => json!({"display_name": next(), "id": next(), "distinct_id": next()}),
                };
            }
        }
    }
}
