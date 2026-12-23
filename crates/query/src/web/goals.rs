//! `WebGoalsQuery`: how many visitors did each action.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{Built, Found, Pick, Results, Web, ask, columns, in_session, is_page, timestamp};
use crate::hogql::Action;
use crate::hogql::ast::{CompareOp, Query};
use crate::hogql::build::*;
use crate::insights::Insight;

/// Five actions, as in PostHog: the pinned ones in the order of pinning, then the newest.
fn shown(web: &Web) -> impl Iterator<Item = &Action> {
    let mut actions: Vec<&Action> = web.target.environment.actions.iter().collect();
    actions.sort_by_key(|action| (action.pinned_at.is_none(), action.pinned_at, -action.id));
    actions.into_iter().take(5)
}

fn build(web: &Web) -> Built<(Query, ())> {
    let matches = shown(web).map(|action| web.target.action("events", &action.steps));
    let matches: Vec<_> = matches.collect::<Built<_>>()?;
    let mut inner = select([
        expr_template("any(person_id)", &[])?.named("w_person"),
        expr_template("min(session.$start_timestamp)", &[])?.named("w_start"),
    ]);
    let start = field(["w_start"]);
    let people = || field(["w_person"]);
    let mut outer = select([
        call("uniqIf", [people(), web.now(&start)]).named("n"),
        call("uniqIf", [people(), web.before(&start)]).named("b"),
    ]);
    for (index, action) in matches.iter().enumerate() {
        for (letter, when) in [
            ("n", web.now(&timestamp())),
            ("b", web.before(&timestamp())),
        ] {
            let name = format!("w_{letter}{index}");
            let count = call("countIf", [and([action.clone(), when])]);
            inner = inner.column(count.named(&name));
            let did = compare(CompareOp::Gt, field([name.as_str()]), 0);
            outer = outer
                .column(call("sum", [field([name.as_str()])]).named(format!("{letter}t{index}")))
                .column(call("uniqIf", [people(), did]).named(format!("{letter}p{index}")));
        }
    }
    let inner = inner
        .from("events")
        .filter(web.during(&timestamp()))
        .filter(in_session())
        .filter(or([is_page()].into_iter().chain(matches)))
        .filter(web.event_filters(Pick::All)?)
        .group_by([field(["$session_id"])]);
    let outer = outer
        .from_query(inner.build(), "w")
        .filter(web.during(&start));
    Ok((outer.build(), ()))
}

pub(super) async fn run(insight: &Insight<'_>, web: &Arc<Web>) -> Found {
    let (answer, ()) = ask(insight, web, build).await?;
    let empty = vec![];
    let row = answer.rows.rows.first().unwrap_or(&empty);
    let get = |index: usize| row.get(index).cloned().unwrap_or(Value::Null);
    let compared = web.previous.is_some();
    let rate = |people: &Value, all: &Value| {
        let (people, all) = (people.as_f64()?, all.as_f64()?);
        Some(if all > 0.0 { people / all } else { 0.0 })
    };
    let before = |value: Value| if compared { value } else { Value::Null };
    let goals = shown(web).enumerate().map(|(index, Action { name, .. })| {
        let at = 2 + 4 * index;
        let (total, people) = (get(at), get(at + 1));
        let (total_before, people_before) = (before(get(at + 2)), before(get(at + 3)));
        let rates = json!([rate(&people, &get(0)), rate(&people_before, &get(1))]);
        json!([name, [people, people_before], [total, total_before], rates])
    });
    let mut goals: Vec<Value> = goals.collect();
    let (order, descending) = web.order();
    let by = match order {
        Some("ConvertingUsers") => Some(1),
        Some("TotalConversions") => Some(2),
        Some("ConversionRate") => Some(3),
        _ => None,
    };
    if let Some(by) = by {
        let value = |goal: &Value| goal[by][0].as_f64().unwrap_or(0.0);
        goals.sort_by(|a, b| match descending {
            true => value(b).total_cmp(&value(a)),
            false => value(a).total_cmp(&value(b)),
        });
    }
    let names = [
        "action_name",
        "converting_users",
        "total_conversions",
        "conversion_rate",
    ];
    let results = Results {
        columns: Some(columns(names)),
        results: goals.into(),
        has_more: false,
    };
    Ok((answer, results))
}
