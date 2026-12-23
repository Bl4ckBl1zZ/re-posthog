//! `WebOverviewQuery`: the numbers at the top.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{Built, Found, Pick, Results, Web, ask, in_session, is_page, timestamp};
use crate::hogql::ast::{Expr, Query};
use crate::hogql::build::*;
use crate::insights::Insight;

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Count,
    Seconds,
    Share,
}

fn item(key: &str, unit: Unit, value: &Value, previous: &Value, more_is_bad: bool) -> Value {
    let scaled = |value: &Value| match (unit, value.as_f64()) {
        (Unit::Share, Some(share)) => json!(share * 100.0),
        _ => value.clone(),
    };
    let (value, previous) = (scaled(value), scaled(previous));
    let change = value.as_f64().zip(previous.as_f64());
    let change = change
        .filter(|(_, previous)| *previous != 0.0)
        .map(|(value, previous)| (100.0 * (value - previous) / previous).round_ties_even() as i64);
    json!({
        "key": key,
        "kind": match unit {
            Unit::Count => "unit",
            Unit::Seconds => "duration_s",
            Unit::Share => "percentage",
        },
        "isIncreaseBad": more_is_bad.then_some(true),
        "value": value,
        "previous": previous,
        "changeFromPreviousPct": change,
    })
}

/// One row: each number now and before.
fn visits(web: &Web) -> Built<(Query, ())> {
    let inner = query_template(
        "SELECT any(person_id) AS w_person, min(session.$start_timestamp) AS w_start,
            any(session.$session_duration) AS w_duration, count() AS w_views,
            any(session.$is_bounce) AS w_bounce
         FROM events WHERE {time} AND {in_session} AND {page} AND {filters}
         GROUP BY $session_id",
        &[
            ("time", web.during(&timestamp())),
            ("in_session", in_session()),
            ("page", is_page()),
            ("filters", web.event_filters(Pick::All)?),
        ],
    )?;
    let numbers = [
        "uniqIf(w_person, {when})",
        "sumIf(w_views, {when})",
        "countIf({when})",
        "avgIf(w_duration, {when})",
        "avgIf(w_bounce, {when})",
    ];
    Ok((both_periods(web, &numbers, inner)?, ()))
}

/// Columns for `numbers` in the current period, then for the period before.
fn both_periods(web: &Web, numbers: &[&str], inner: Query) -> Built<Query> {
    let start = field(["w_start"]);
    let mut columns: Vec<Expr> = vec![];
    for when in [web.now(&start), web.before(&start)] {
        for number in numbers {
            columns.push(expr_template(number, &[("when", when.clone())])?);
        }
    }
    let named = columns.into_iter().enumerate();
    let named = named.map(|(index, column)| column.named(format!("n{index}")));
    Ok(select(named).from_query(inner, "w").build())
}

/// Conversions count when they happen, not when their session started.
fn conversions(web: &Web) -> Built<(Query, ())> {
    let goal = web.goal()?.unwrap_or(false.into());
    let inner = query_template(
        "SELECT person_id AS w_person, timestamp AS w_start
         FROM events WHERE {time} AND {in_session} AND {goal} AND {filters}",
        &[
            ("time", web.during(&timestamp())),
            ("in_session", in_session()),
            ("goal", goal),
            ("filters", web.event_filters(Pick::All)?),
        ],
    )?;
    let numbers = ["countIf({when})", "uniqIf(w_person, {when})"];
    Ok((both_periods(web, &numbers, inner)?, ()))
}

pub(super) async fn run(insight: &Insight<'_>, web: &Arc<Web>) -> Found {
    let (answer, ()) = ask(insight, web, visits).await?;
    let row = answer.rows.rows.first().cloned().unwrap_or_default();
    let compared = web.previous.is_some();
    // Pairs of now and before.
    let pairs = |row: &[Value], count: usize| {
        let get = |index| row.get(index).cloned().unwrap_or(Value::Null);
        let pair = |index| match compared {
            true => (get(index), get(index + count)),
            false => (get(index), Value::Null),
        };
        (0..count).map(pair).collect::<Vec<_>>()
    };
    let found = pairs(&row, 5);
    let show = |key, unit, index: usize| {
        let (now, before) = &found[index];
        item(key, unit, now, before, key == "bounce rate")
    };
    let results = if web.node.conversion_goal.is_none() {
        vec![
            show("visitors", Unit::Count, 0),
            show("views", Unit::Count, 1),
            show("sessions", Unit::Count, 2),
            show("session duration", Unit::Seconds, 3),
            show("bounce rate", Unit::Share, 4),
        ]
    } else {
        let (reached, ()) = ask(insight, web, conversions).await?;
        let row = reached.rows.rows.first().cloned().unwrap_or_default();
        let reached = pairs(&row, 2);
        let rate = |people: &Value, visitors: &Value| {
            let share = people.as_f64().zip(visitors.as_f64());
            let share = share.filter(|(_, visitors)| *visitors > 0.0);
            json!(share.map(|(people, visitors)| people / visitors))
        };
        let (total, people, visitors) = (&reached[0], &reached[1], &found[0]);
        let now = rate(&people.0, &visitors.0);
        let before = rate(&people.1, &visitors.1);
        vec![
            show("visitors", Unit::Count, 0),
            item("total conversions", Unit::Count, &total.0, &total.1, false),
            item(
                "unique conversions",
                Unit::Count,
                &people.0,
                &people.1,
                false,
            ),
            item("conversion rate", Unit::Share, &now, &before, false),
        ]
    };
    let results = Results {
        columns: None,
        results: results.into(),
        has_more: false,
    };
    Ok((answer, results))
}
