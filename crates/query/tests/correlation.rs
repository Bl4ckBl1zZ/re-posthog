//! What goes with coming through a funnel, over a few people, with results worked out by hand.
#![allow(clippy::unwrap_used)]

mod common;

use app_core::context::Context;
use app_core::query::{Freshness, QueryEngine as _, QueryRequest};
use app_query::engine::{Engine, Target};
use common::{event, insert, insight_engine, person, with};
use serde_json::{Value, json};

/// The window is a day.
///
/// - 1 (pro) views, asks for help, buys, and says thanks. Says hello before all that.
/// - 2 (pro) views, asks for help twice and buys.
/// - 3 (free) views, leaves, views again an hour later and buys.
/// - 4 (free) views and sees an error.
/// - 5 (free) views, sees an error and asks for help.
/// - 6 (nobody knows them) sees an error, views, and sees another one two days later.
/// - 7 asks for help, but never views.
///
/// So 3 came through and 3 got lost.
async fn setup(context: &Context) -> (Engine, Target) {
    let (engine, target) = insight_engine(context, |_| {}).await;
    let team = target.team.id;
    let row = |team, who: u128, name: &str, time: &str| {
        let row = event(
            team,
            name,
            &who.to_string(),
            &format!("2026-10-{time}:00"),
            json!({"run": "u~"}),
        );
        let changes = json!({"person_id": person(who), "group_0": format!("g{}", who % 2)});
        with(row, changes)
    };
    let own = |who, name, time| row(team, who, name, time);
    let other = app_core::testing::new_team(context).await.id;
    let rows = vec![
        own(1, "hello", "13 08:00"),
        own(1, "$pageview", "13 09:00"),
        own(1, "help", "13 09:05"),
        own(1, "purchase", "13 09:10"),
        own(1, "thanks", "13 09:15"),
        own(2, "$pageview", "13 10:00"),
        own(2, "help", "13 10:01"),
        own(2, "help", "13 10:02"),
        own(2, "purchase", "13 10:03"),
        own(3, "$pageview", "13 11:00"),
        own(3, "leave", "13 11:01"),
        own(3, "$pageview", "13 12:00"),
        own(3, "purchase", "13 12:01"),
        own(4, "$pageview", "13 13:00"),
        own(4, "error", "13 13:01"),
        own(5, "$pageview", "13 14:00"),
        own(5, "error", "13 14:01"),
        own(5, "help", "13 14:02"),
        own(6, "error", "13 14:59"),
        own(6, "$pageview", "13 15:00"),
        own(6, "error", "15 15:00"),
        own(7, "help", "13 16:00"),
        // The same person in another project.
        row(other, 3, "secret", "13 12:00"),
    ];
    insert(&context.clickhouse, "events", &rows).await;
    let known = |team, who: u128, plan: &str| {
        json!({"team_id": team, "id": person(who), "is_identified": true,
            "properties": json!({"plan": plan, "email": format!("{who}@example.com")}).to_string(),
            "created_at": "2026-01-01 00:00:00", "version": 1, "is_deleted": 0})
    };
    let persons = [
        known(team, 1, "pro"),
        known(team, 2, "pro"),
        known(team, 3, "free"),
        known(team, 4, "free"),
        known(team, 5, "free"),
        known(team, 7, "pro"),
        known(other, 6, "secret"),
    ];
    insert(&context.clickhouse, "persons", &persons).await;
    (engine, target)
}

fn funnel(changes: Value) -> Value {
    let step = |event: &str| json!({"kind": "EventsNode", "event": event, "name": event});
    let query = json!({"kind": "FunnelsQuery",
        "dateRange": {"date_from": "2026-10-12", "date_to": "2026-11-09"},
        "series": [step("$pageview"), step("purchase")],
        "funnelsFilter": {"funnelWindowInterval": 1, "funnelWindowIntervalUnit": "day"}});
    with(query, changes)
}

fn correlation(funnel: Value, changes: Value) -> Value {
    with(
        json!({"kind": "FunnelCorrelationQuery", "source": funnel}),
        changes,
    )
}

fn properties(names: &[&str]) -> Value {
    json!({"funnelCorrelationType": "properties", "funnelCorrelationNames": names})
}

async fn ask(engine: &Engine, target: &Target, query: Value) -> Result<Value, String> {
    let request = QueryRequest {
        query,
        filters_override: None,
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    let answer = engine.run(target.team.id, request).await;
    let answer = answer.map_err(|error| format!("{error:?}"))?;
    Ok(answer.results)
}

/// `name=value success failure odds type`, and the totals.
fn shown(results: &Value) -> Vec<String> {
    let totals = format!(
        "{} of {}",
        results["success_total"], results["failure_total"]
    );
    let rows = results["events"].as_array().unwrap().iter().map(|row| {
        let value = row["value"].as_str().map(|value| format!("={value}"));
        format!(
            "{}{} {} {} {:.4} {}",
            row["name"].as_str().unwrap(),
            value.unwrap_or_default(),
            row["success_count"],
            row["failure_count"],
            row["odds_ratio"].as_f64().unwrap(),
            row["correlation_type"].as_str().unwrap(),
        )
    });
    [totals].into_iter().chain(rows).collect()
}

#[tokio::test]
async fn events_and_properties() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let mut wrong = vec![];
    for (name, query, expected) in [
        (
            "events",
            correlation(funnel(json!({})), json!({})),
            // error: 1 * 2 / (4 * 3). help: 3 * 3 / (2 * 2). What 3 did before the second
            // view, and what 1 did before and after, was not on the way.
            vec![
                "3 of 3",
                "error 0 2 0.1667 failure",
                "help 2 1 2.2500 success",
            ],
        ),
        (
            "without one",
            correlation(
                funnel(json!({})),
                json!({"funnelCorrelationExcludeEventNames": ["error"]}),
            ),
            vec!["3 of 3", "help 2 1 2.2500 success"],
        ),
        (
            "properties",
            correlation(funnel(json!({})), properties(&["plan"])),
            // pro: 3 * 4 / (2 * 1). Nobody knows 6: 1 * 3 / (4 * 2). free: 2 * 2 / (3 * 3).
            vec![
                "3 of 3",
                "plan=pro 2 0 6.0000 success",
                "plan= 0 1 0.3750 failure",
                "plan=free 1 2 0.4444 failure",
            ],
        ),
        (
            "in any order",
            correlation(
                funnel(json!({"funnelsFilter": {"funnelOrderType": "unordered",
                    "funnelWindowInterval": 1, "funnelWindowIntervalUnit": "day"}})),
                json!({"funnelCorrelationExcludeEventNames": ["leave"]}),
            ),
            vec![
                "3 of 3",
                "error 0 2 0.1667 failure",
                "help 2 1 2.2500 success",
            ],
        ),
        (
            "groups all came through",
            correlation(
                funnel(json!({"aggregation_group_type_index": 0})),
                json!({}),
            ),
            vec!["2 of 0"],
        ),
    ] {
        let results = ask(&engine, &target, query).await.unwrap();
        let shown = shown(&results);
        if shown != expected {
            wrong.push(format!("{name}: {shown:#?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    for (query, message) in [
        (
            correlation(funnel(json!({})), properties(&[])),
            "at least one property",
        ),
        (
            correlation(json!({"kind": "TrendsQuery"}), json!({})),
            "needs a funnel",
        ),
        (
            correlation(
                funnel(json!({"funnelsFilter": {"funnelAggregateByHogQL": "distinct_id"}})),
                properties(&["plan"]),
            ),
            "Only persons and groups have properties",
        ),
        (
            correlation(funnel(json!({"series": []})), json!({})),
            "at least two steps",
        ),
    ] {
        let error = ask(&engine, &target, query).await.unwrap_err();
        assert!(error.contains(message), "{error}");
    }
}

#[tokio::test]
async fn people_behind_a_number() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let node = |event: &str| json!({"funnelCorrelationPersonEntity": {"kind": "EventsNode", "event": event}});
    let value = |value: &str| {
        json!({"funnelCorrelationPropertyValues": [
        {"key": "plan", "value": value, "type": "person", "operator": "exact"}]})
    };
    for (chosen, converted, expected) in [
        (node("help"), true, vec![1, 2]),
        (node("help"), false, vec![5]),
        (node("error"), false, vec![4, 5]),
        (value("pro"), true, vec![1, 2]),
        (value("free"), false, vec![4, 5]),
        (value(""), false, vec![6]),
        (value(""), true, vec![]),
    ] {
        let source = with(
            json!({"kind": "FunnelCorrelationActorsQuery",
                "funnelCorrelationPersonConverted": converted,
                "source": correlation(funnel(json!({})), json!({}))}),
            chosen.clone(),
        );
        let query =
            json!({"kind": "ActorsQuery", "select": ["id"], "orderBy": [], "source": source});
        // A cohort of them has the same people.
        let people = engine.people(target.team.id, &query).await.unwrap();
        let wanted = expected.iter().map(|who| person(*who).to_string());
        assert_eq!(people.ids, wanted.collect::<Vec<_>>());
        let found = ask(&engine, &target, query).await.unwrap();
        let expected: Vec<_> = expected
            .into_iter()
            .map(|who| json!([person(who)]))
            .collect();
        assert_eq!(found, json!(expected), "{chosen} {converted}");
    }
    let nothing = json!({"kind": "FunnelCorrelationActorsQuery",
        "source": correlation(funnel(json!({})), json!({}))});
    let error = ask(&engine, &target, nothing).await.unwrap_err();
    assert!(error.contains("Choose one event"), "{error}");
}

/// The SQL that a real PostHog is asked with the same rules, see `tests/differential`.
#[tokio::test]
async fn as_the_sql_for_posthog() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let questions = include_str!("../../../tests/differential/g2_questions.json");
    let questions: Vec<Value> = serde_json::from_str(questions).unwrap();
    let sql = async |name: &str| {
        let question = questions.iter().find(|one| one["name"] == name).unwrap();
        let rows = ask(&engine, &target, question["query"].clone()).await;
        let rows = rows.unwrap_or_else(|error| panic!("{name}: {error}"));
        let rows = rows.as_array().unwrap().iter().map(|row| {
            let odds = row[5].as_f64().unwrap();
            format!(
                "{} {} {} {odds:.4}",
                row[0].as_str().unwrap(),
                row[1],
                row[2]
            )
        });
        rows.collect::<Vec<_>>()
    };
    assert_eq!(
        sql("correlation events").await,
        ["error 0 2 0.1667", "help 2 1 2.2500"]
    );
    assert_eq!(
        sql("correlation plan").await,
        [" 0 1 0.3750", "free 1 2 0.4444", "pro 2 0 6.0000"]
    );
    // All others at least have an answer.
    let mut wrong = vec![];
    for question in &questions {
        if let Err(error) = ask(&engine, &target, question["query"].clone()).await {
            wrong.push(format!("{}: {error}", question["name"]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Few values, but with more text than there should be in memory.
#[tokio::test]
async fn long_values_are_too_many() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let long = |who: u128| {
        let texts = json!({"plan": "same", "long": format!("{who}").repeat(1_500_000)});
        json!({"team_id": target.team.id, "id": person(who), "is_identified": true,
            "properties": texts.to_string(), "created_at": "2026-01-01 00:00:00",
            "version": 2, "is_deleted": 0})
    };
    let rows: Vec<Value> = (1..=5).map(long).collect();
    insert(&context.clickhouse, "persons", &rows).await;
    let query = correlation(funnel(json!({})), properties(&["plan", "long"]));
    let results = ask(&engine, &target, query).await.unwrap();
    assert_eq!(results["too_many_values"], json!(["long"]));
    let shown = shown(&results);
    assert!(
        shown.iter().any(|row| row.starts_with("plan=same 3 2 ")),
        "{shown:?}"
    );
}
