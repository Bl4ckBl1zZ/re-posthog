//! Trends over a few events, with results worked out by hand.
#![allow(clippy::unwrap_used)]

mod common;

use app_core::context::Context;
use app_core::query::{Freshness, QueryEngine as _, QueryRequest, QueryResponse};
use app_query::engine::{Engine, Target};
use common::{event, insert, insight_engine, person, with};
use serde_json::{Value, json};

async fn ask(engine: &Engine, target: &Target, query: Value) -> Result<QueryResponse, String> {
    let request = QueryRequest {
        query,
        filters_override: None,
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    let answer = engine.run(target.team.id, request).await;
    answer.map_err(|error| format!("{error:?}"))
}

/// Label, numbers and whole of each line.
async fn lines(engine: &Engine, target: &Target, changes: Value) -> String {
    let base = json!({"kind": "TrendsQuery",
        "dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-05"},
        "series": [{"kind": "EventsNode", "event": "view"}]});
    let answer = match ask(engine, target, with(base, changes)).await {
        Ok(answer) => answer,
        Err(error) => return error,
    };
    let lines = answer.results.as_array().unwrap().iter().map(|line| {
        let compare = line["compare_label"].as_str().unwrap_or_default();
        match line.get("aggregated_value") {
            Some(total) => format!("{}{compare} {total}", line["label"].as_str().unwrap()),
            None => {
                format!(
                    "{}{compare} {} {}",
                    line["label"].as_str().unwrap(),
                    line["data"],
                    line["count"]
                )
            }
        }
    });
    lines.collect::<Vec<_>>().join("; ")
}

/// Ann (1) and Bob (2) view and buy in March 2024, in Berlin (UTC+1).
async fn setup(context: &Context) -> (Engine, Target) {
    let (engine, target) = insight_engine(context, |team| {
        team.timezone = "Europe/Berlin".into();
        team.week_starts_monday = true;
    })
    .await;
    let team = target.team.id;
    let row = |who: u128, name: &str, time: &str, properties: Value| {
        let row = event(team, name, &who.to_string(), time, properties);
        let session = format!("s{who}-{}", &time[..10]);
        with(
            row,
            json!({"person_id": person(who), "session_id": session, "group_0": format!("g{}", who % 2)}),
        )
    };
    let view = |who, time, browser: Value| {
        row(
            who,
            "view",
            time,
            json!({"$browser": browser, "ms": 10 * who as i64}),
        )
    };
    let buy = |who, time, price: Value| {
        row(
            who,
            "buy",
            time,
            json!({"price": price, "$browser": "Firefox"}),
        )
    };
    let rows = vec![
        // The day before in UTC, but 1 March in Berlin.
        view(1, "2024-02-29 23:30:00", json!("Chrome")),
        view(1, "2024-03-01 10:00:00", json!("Chrome")),
        view(2, "2024-03-01 11:00:00", json!("Safari")),
        view(1, "2024-03-03 10:00:00", json!("Chrome")),
        view(2, "2024-03-05 22:59:59", json!(null)),
        // 6 March in Berlin.
        view(2, "2024-03-05 23:00:00", json!("Chrome")),
        // Before the range.
        view(1, "2024-02-26 10:00:00", json!("Chrome")),
        buy(1, "2024-03-01 12:00:00", json!(10)),
        buy(1, "2024-03-03 12:00:00", json!("20")),
        buy(2, "2024-03-03 13:00:00", json!(6)),
        buy(2, "2024-03-03 14:00:00", json!("free")),
    ];
    insert(&context.clickhouse, "events", &rows).await;
    (engine, target)
}

fn views(math: &str) -> Value {
    json!({"series": [{"kind": "EventsNode", "event": "view", "math": math}]})
}

fn price(math: &str) -> Value {
    json!({"series": [{"kind": "EventsNode", "event": "buy", "math": math, "math_property": "price"}]})
}

fn by(filter: Value) -> Value {
    json!({"breakdownFilter": filter})
}

#[tokio::test]
async fn numbers() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let two = json!([{"kind": "EventsNode", "event": "view", "name": "view"},
        {"kind": "EventsNode", "event": "buy", "custom_name": "Sales"}]);
    let formula = |text: &str| json!({"series": two, "trendsFilter": {"formula": text}});
    let shown = |display: &str| json!({"trendsFilter": {"display": display}});
    let browser = by(json!({"breakdown": "$browser", "breakdown_type": "event"}));
    let none = "$$_posthog_breakdown_null_$$";
    let other = "$$_posthog_breakdown_other_$$";
    let cases = vec![
        (json!({}), "view [3,0,1,0,1] 5".to_owned()),
        (views("dau"), "view [2,0,1,0,1] 4".into()),
        // Seven days: Ann from 26 February counts until 3 March.
        (views("weekly_active"), "view [2,2,2,2,2] 10".into()),
        (
            with(
                views("weekly_active"),
                json!({"dateRange": {"date_from": "2024-02-25", "date_to": "2024-03-13"}}),
            ),
            "view [0,1,1,1,1,2,2,2,2,2,2,2,2,2,1,1,1,0] 25".into(),
        ),
        (
            with(views("weekly_active"), json!({"interval": "week"})),
            "view [2,1] 3".into(),
        ),
        (
            with(views("monthly_active"), json!({"interval": "week"})),
            "view [1,2] 3".into(),
        ),
        (
            with(views("weekly_active"), shown("BoldNumber")),
            "view 2".into(),
        ),
        (views("unique_session"), "view [3,0,1,0,1] 5".into()),
        (
            json!({"series": [{"kind": "EventsNode", "event": "view", "math": "unique_group", "math_group_type_index": 0}]}),
            "view [2,0,1,0,1] 4".into(),
        ),
        (price("sum"), "buy [10,0,26,0,0] 36".into()),
        (price("avg"), "buy [10,0,13,0,0] 23".into()),
        (price("max"), "buy [10,0,20,0,0] 30".into()),
        (price("median"), "buy [10,0,13,0,0] 23".into()),
        (with(price("avg"), shown("BoldNumber")), "buy 12".into()),
        (
            views("avg_count_per_actor"),
            "view [1.5,0,1,0,1] 3.5".into(),
        ),
        (
            with(views("max_count_per_actor"), shown("BoldNumber")),
            "view 3".into(),
        ),
        (
            json!({"series": [{"kind": "EventsNode", "event": "view", "math": "hogql", "math_hogql": "uniq(person_id) * 2 AS x"}]}),
            "view [4,0,2,0,2] 8".into(),
        ),
        // Ann viewed for the first time in February.
        (views("first_time_for_user"), "view [1,0,0,0,0] 1".into()),
        (
            with(
                views("first_matching_event_for_user"),
                json!({"properties": [{"key": "$browser", "operator": "is_not_set", "value": "is_not_set"}]}),
            ),
            "view [0,0,0,0,1] 1".into(),
        ),
        (
            with(
                views("first_time_for_user"),
                json!({"properties": [{"key": "$browser", "operator": "is_not_set", "value": "is_not_set"}]}),
            ),
            "view [0,0,0,0,0] 0".into(),
        ),
        (
            json!({"series": [{"kind": "EventsNode"}]}),
            "All events [4,0,4,0,1] 9".into(),
        ),
        (
            json!({"series": [{"kind": "GroupNode", "nodes": [{"kind": "EventsNode", "event": "view"},
            {"kind": "EventsNode", "event": "buy", "properties": [{"key": "price", "value": 6}]}]}]}),
            "view, buy [3,0,2,0,1] 6".into(),
        ),
        (json!({"interval": "week"}), "view [4,1] 5".into()),
        (json!({"interval": "month"}), "view [5] 5".into()),
        (
            json!({"interval": "hour", "dateRange": {"date_from": "2024-03-01T00:00:00", "date_to": "2024-03-01T02:00:00"}}),
            "view [1,0,0] 1".into(),
        ),
        (shown("BoldNumber"), "view 5".into()),
        (
            shown("ActionsLineGraphCumulative"),
            "view [3,3,4,4,5] 5".into(),
        ),
        (
            with(views("dau"), shown("ActionsLineGraphCumulative")),
            "view [2,2,2,2,2] 2".into(),
        ),
        (
            json!({"trendsFilter": {"smoothingIntervals": 3}}),
            "view [3,1,1,0,0] 5".into(),
        ),
        (
            json!({"dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-05", "daysOfWeek": [5, 7]}}),
            "view [3,1] 4".into(),
        ),
        (
            json!({"compareFilter": {"compare": true}}),
            "viewcurrent [3,0,1,0,1] 5; viewprevious [0,1,0,0,0] 1".into(),
        ),
        (
            json!({"compareFilter": {"compare": true, "compare_to": "-1w"}, "trendsFilter": {"display": "BoldNumber"}}),
            "viewcurrent 5; viewprevious 1".into(),
        ),
        (
            formula("A / (A + B) * 100"),
            "Formula (A / (A + B) * 100) [75,0,25,0,100] 55.55555555555556".into(),
        ),
        (
            with(formula("A - B"), browser.clone()),
            format!(
                "Formula (A - B) [2,0,1,0,0] 3; Formula (A - B) [1,0,0,0,0] 1; Formula (A - B) [-1,0,-3,0,0] -4; Formula (A - B) [0,0,0,0,1] 1"
            ),
        ),
        (
            json!({"series": two}),
            "view [3,0,1,0,1] 5; buy [1,0,3,0,0] 4".into(),
        ),
        (
            browser.clone(),
            format!("Chrome [2,0,1,0,0] 3; Safari [1,0,0,0,0] 1; {none} [0,0,0,0,1] 1"),
        ),
        (
            by(json!({"breakdown": "$browser", "breakdown_limit": 1})),
            format!("Chrome [2,0,1,0,0] 3; {other} [1,0,0,0,1] 2"),
        ),
        (
            by(
                json!({"breakdown": "$browser", "breakdown_limit": 1, "breakdown_hide_other_aggregation": true}),
            ),
            "Chrome [2,0,1,0,0] 3".into(),
        ),
        (
            with(browser.clone(), shown("ActionsPie")),
            format!("Chrome 3; Safari 1; {none} 1"),
        ),
        (
            with(browser.clone(), views("weekly_active")),
            format!("Chrome [1,1,1,1,1] 5; Safari [1,1,1,1,1] 5; {none} [0,0,0,0,1] 1"),
        ),
        (
            with(browser.clone(), json!({"series": two})),
            format!(
                "view - Chrome [2,0,1,0,0] 3; view - Safari [1,0,0,0,0] 1; view - {none} [0,0,0,0,1] 1; buy - Firefox [1,0,3,0,0] 4"
            ),
        ),
        (
            by(
                json!({"breakdowns": [{"property": "$browser", "type": "event"}, {"property": "person_id", "type": "hogql"}], "breakdown_limit": 1}),
            ),
            format!(
                "Chrome::{} [2,0,1,0,0] 3; {other}::{other} [1,0,0,0,1] 2",
                person(1)
            ),
        ),
        (
            by(json!({"breakdown": "ms", "breakdown_histogram_bin_count": 2})),
            "[10,15] [2,0,1,0,0] 3; [15,20.01] [1,0,0,0,1] 2".into(),
        ),
        (
            by(json!({"breakdown": "all", "breakdown_type": "cohort"})),
            "all users [3,0,1,0,1] 5".into(),
        ),
        (
            json!({"series": [{"kind": "EventsNode", "event": "view", "math": "sum", "math_property": "$session_duration"}]}),
            "view [7200,0,7200,0,1] 14401".into(),
        ),
        (
            json!({"trendsFilter": {"display": "Metric"}, "series": [{"kind": "EventsNode", "event": "view", "math": "dau"}]}),
            "viewcurrent [2,0,1,0,1] 2; viewprevious [0,1,0,0,0] 1".into(),
        ),
        (
            json!({"trendsFilter": {"display": "SlopeGraph"}}),
            "view [3,1] 5".into(),
        ),
    ];
    let mut wrong = String::new();
    for (changes, expected) in cases {
        let found = lines(&engine, &target, changes.clone()).await;
        if found != expected {
            wrong.push_str(&format!(
                "{changes}\n  expected {expected}\n  found    {found}\n"
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

#[tokio::test]
async fn whole_answer() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let query = json!({"kind": "InsightVizNode", "source": {"kind": "TrendsQuery", "interval": "week",
        "series": [{"kind": "EventsNode", "event": "view", "name": "Page seen"}],
        "dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-05"}}});
    let answer = ask(&engine, &target, query).await.unwrap();
    assert_eq!(
        answer.results,
        json!([{"label": "view", "custom_name": "Page seen", "order": 0, "count": 5, "data": [4, 1],
            "days": ["2024-02-26", "2024-03-04"], "labels": ["1–3 Mar", "4–5 Mar"]}])
    );
    assert_eq!(
        json!(answer.more),
        json!({"resolved_date_range": {
            "date_from": "2024-03-01T00:00:00+01:00", "date_to": "2024-03-05T23:59:59.999999+01:00"}})
    );
}

#[tokio::test]
async fn wrong_queries() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    for (changes, expected) in [
        (json!({"series": []}), "at least one series"),
        (
            json!({"series": [{"kind": "EventsNode", "math": "sum"}]}),
            "Choose the property",
        ),
        (
            json!({"series": [{"kind": "EventsNode", "math": "magic"}]}),
            "cannot be measured as `magic`",
        ),
        (
            json!({"series": [{"kind": "DataWarehouseNode"}]}),
            "no external tables",
        ),
        (
            json!({"dateRange": {"date_from": "soon"}}),
            "`soon` is not a date",
        ),
        (json!({"trendsFilter": {"formula": "A + B"}}), "only 1"),
        (
            json!({"interval": "minute", "dateRange": {"date_from": "2020-01-01"}}),
            "too many intervals",
        ),
        (
            by(json!({"breakdown": 987654321, "breakdown_type": "cohort"})),
            "cohort",
        ),
        (
            json!({"trendsFilter": {"display": "BoxPlot"}}),
            "not supported yet",
        ),
    ] {
        let found = lines(&engine, &target, changes.clone()).await;
        assert!(found.contains(expected), "{changes}: {found}");
    }
}

#[tokio::test]
async fn actions() {
    let context = common::context().await;
    let (_, target) = setup(&context).await;
    let steps = json!([{"event": "buy", "properties": [{"key": "price", "operator": "gt", "value": 8}]},
        {"event": "view", "properties": [{"key": "$browser", "value": "Safari"}]}]);
    let add = |project: i64| {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO actions (project_id, name, steps) VALUES ($1, 'Good', $2) RETURNING id",
        )
        .bind(project)
        .bind(steps.clone())
        .fetch_one(&context.postgres)
    };
    let own = add(target.team.project_id.0).await.unwrap();
    let (engine, other) = insight_engine(&context, |_| {}).await;
    let foreign = add(other.team.project_id.0).await.unwrap();
    // The engine above knows only the team of `other`.
    drop(engine);
    let engine = common::engine_of(&context, &target.team);
    let series =
        |id: i64| json!({"series": [{"kind": "ActionsNode", "id": id, "name": "Old name"}]});
    assert_eq!(
        lines(&engine, &target, series(own)).await,
        "Good [2,0,1,0,0] 3"
    );
    assert_eq!(lines(&engine, &target, series(foreign)).await, "");
    let sql = |text: &str| json!({"kind": "HogQLQuery", "query": text});
    let answer = ask(
        &engine,
        &target,
        sql("SELECT count() FROM events AS e WHERE matchesAction('Good')"),
    )
    .await;
    assert_eq!(answer.unwrap().results, json!([[3]]));
    let text = format!("SELECT count() FROM events WHERE matchesAction({foreign})");
    assert!(
        ask(&engine, &target, sql(&text))
            .await
            .unwrap_err()
            .contains("no such action")
    );
}
