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
            Some(total) if line["days"] == json!([]) => {
                format!("{}{compare} {total}", line["label"].as_str().unwrap())
            }
            _ => {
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
            "Formula (A - B) [2,0,1,0,0] 3; Formula (A - B) [1,0,0,0,0] 1; Formula (A - B) [-1,0,-3,0,0] -4; Formula (A - B) [0,0,0,0,1] 1".into(),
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
            with(
                by(json!({"breakdown": "concat(properties.$browser, '/?')", "breakdown_type": "hogql", "breakdown_normalize_url": true})),
                shown("ActionsPie"),
            ),
            "Chrome 3; / 1; Safari 1".into(),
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
            "view [3,1] 4".into(),
        ),
        (
            with(views("weekly_active"), shown("SlopeGraph")),
            "view [2,2] 10".into(),
        ),
        // The last hour counts as a whole.
        (
            with(
                views("weekly_active"),
                json!({"interval": "hour",
                    "dateRange": {"date_from": "2024-03-05T22:00:00", "date_to": "2024-03-05T23:30:00", "explicitDate": true},
                    "properties": [{"key": "$browser", "type": "event", "operator": "is_not_set"}]}),
            ),
            "view [0,1] 1".into(),
        ),
        // Sessions without a page have no bounce.
        (
            by(json!({"breakdown": "$is_bounce", "breakdown_type": "session"})),
            format!("{none} [3,0,1,0,1] 5"),
        ),
        // A comparison has no order of its own for no value.
        (
            with(
                with(formula("A - B"), browser.clone()),
                json!({"compareFilter": {"compare": true}}),
            ),
            "Formula (A - B)current [2,0,1,0,0] 3; Formula (A - B)current [0,0,0,0,1] 1; Formula (A - B)current [1,0,0,0,0] 1; Formula (A - B)current [-1,0,-3,0,0] -4; Formula (A - B)previous [0,1,0,0,0] 1".into(),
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

/// As in the answers of PostHog: the event is named beside a cohort if there is another series,
/// or if all users are asked for too.
#[tokio::test]
async fn names_of_cohorts() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let sql = "INSERT INTO cohorts (project_id, name) VALUES ($1, 'fans') RETURNING id";
    let fans = sqlx::query_scalar::<_, i64>(sql).bind(target.team.project_id);
    let fans = fans.fetch_one(&context.postgres).await.unwrap();
    let sql = "INSERT INTO cohort_calculations (cohort_id, team_id, version) VALUES ($1, $2, 1)";
    let calculated = sqlx::query(sql).bind(fans).bind(target.team.id);
    calculated.execute(&context.postgres).await.unwrap();
    let ann =
        json!({"team_id": target.team.id, "cohort_id": fans, "version": 1, "person_id": person(1)});
    insert(&context.clickhouse, "cohort_members", &[ann]).await;
    for (breakdown, expected) in [
        (json!([fans]), vec!["fans"]),
        (json!(["all"]), vec!["all users"]),
        (
            json!(["all", fans]),
            vec!["view - all users", "view - fans"],
        ),
    ] {
        let query = json!({"kind": "TrendsQuery", "series": [{"kind": "EventsNode", "event": "view"}],
            "dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-05"},
            "breakdownFilter": {"breakdown": breakdown, "breakdown_type": "cohort"}});
        let answer = ask(&engine, &target, query).await.unwrap();
        let labels = answer.results.as_array().unwrap().iter();
        let labels: Vec<_> = labels.map(|line| line["label"].as_str().unwrap()).collect();
        assert_eq!(labels, expected, "{breakdown}");
    }
}

/// The shown value has the largest sum of what is shown, not of the events.
#[tokio::test]
async fn smoothing_decides_which_values_are_shown() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let open = |who: u128, day: u32, version: &str| {
        let time = format!("2024-03-0{day} 10:00:00");
        let properties = json!({"version": version});
        let row = event(target.team.id, "open", &who.to_string(), &time, properties);
        with(row, json!({"person_id": person(who)}))
    };
    let rows = [
        open(1, 1, "early"),
        open(2, 1, "early"),
        open(3, 5, "late"),
        open(4, 5, "late"),
        open(5, 5, "late"),
    ];
    insert(&context.clickhouse, "events", &rows).await;
    let other = "$$_posthog_breakdown_other_$$";
    for (math, smoothing, expected) in [
        (
            "total",
            1,
            format!("late [0,0,0,0,3] 3; {other} [2,0,0,0,0] 2"),
        ),
        (
            "total",
            2,
            format!("early [2,1,0,0,0] 3; {other} [0,0,0,0,1] 1"),
        ),
        (
            "weekly_active",
            2,
            format!("early [2,2,2,2,2] 10; {other} [0,0,0,0,1] 1"),
        ),
    ] {
        let changes = json!({"series": [{"kind": "EventsNode", "event": "open", "math": math}],
            "trendsFilter": {"smoothingIntervals": smoothing},
            "breakdownFilter": {"breakdown": "version", "breakdown_type": "event", "breakdown_limit": 1}});
        let found = lines(&engine, &target, changes).await;
        assert_eq!(found, expected, "{math} {smoothing}");
    }

    // The averages are not rounded for this choice, see docs/differences.md: `even` is
    // 1.9 each day and is shown, although `odd` has 1, 2 and 2 after rounding.
    let paid = |day: u32, version: &str, amount: f64| {
        let time = format!("2024-03-0{day} 10:00:00");
        let properties = json!({"version": version, "amount": amount});
        event(target.team.id, "paid", "p", &time, properties)
    };
    let mut rows: Vec<Value> = (1..=3).map(|day| paid(day, "even", 1.9)).collect();
    rows.extend([(1, 1.0), (2, 3.0), (3, 1.0)].map(|(day, amount)| paid(day, "odd", amount)));
    insert(&context.clickhouse, "events", &rows).await;
    let changes = json!({
        "dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-03"},
        "series": [{"kind": "EventsNode", "event": "paid", "math": "sum", "math_property": "amount"}],
        "trendsFilter": {"smoothingIntervals": 2},
        "breakdownFilter": {"breakdown": "version", "breakdown_type": "event", "breakdown_limit": 1}});
    let found = lines(&engine, &target, changes).await;
    assert_eq!(found, format!("even [1,1,1] 3; {other} [1,2,2] 5"));
}

/// As in PostHog, where it is a number.
#[tokio::test]
async fn bounces_are_0_and_1() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let page = |session: &str, time: &str| {
        let row = event(target.team.id, "$pageview", session, time, json!({}));
        with(row, json!({"session_id": session}))
    };
    let rows = [
        page("one", "2024-03-02 10:00:00"),
        page("two", "2024-03-02 10:00:00"),
        page("two", "2024-03-02 10:01:00"),
    ];
    insert(&context.clickhouse, "events", &rows).await;
    let changes = json!({"series": [{"kind": "EventsNode", "event": "$pageview"}],
        "breakdownFilter": {"breakdown": "$is_bounce", "breakdown_type": "session"}});
    assert_eq!(
        lines(&engine, &target, changes).await,
        "0 [0,2,0,0,0] 2; 1 [0,1,0,0,0] 1"
    );
}

/// What the lines of a formula have besides their numbers, as in PostHog.
#[tokio::test]
async fn formula_lines() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let query = |display: &str| {
        json!({"kind": "TrendsQuery", "interval": "week",
            "series": [{"kind": "EventsNode", "event": "view"}, {"kind": "EventsNode", "event": "buy"}],
            "breakdownFilter": {"breakdown": "$browser", "breakdown_type": "event"},
            "trendsFilter": {"display": display, "formula": "A + B"},
            "dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-05"}})
    };
    let answer = ask(&engine, &target, query("ActionsPie")).await.unwrap();
    assert!(answer.results[0]["data"].is_null());
    assert_eq!(answer.results[0]["days"], json!([]));
    let answer = ask(&engine, &target, query("ActionsBar")).await.unwrap();
    let lines = answer.results.as_array().unwrap();
    let names = lines.iter().map(|line| &line["breakdown_value"]);
    // Values that the first series does not have come last.
    let expected = [
        "Chrome",
        "Safari",
        "Firefox",
        "$$_posthog_breakdown_null_$$",
    ];
    assert_eq!(names.collect::<Vec<_>>(), expected);
    assert_eq!(lines[2]["aggregated_value"], 0);
    assert_eq!(lines[0].get("aggregated_value"), None);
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
            "A numeric property must be selected",
        ),
    ] {
        let found = lines(&engine, &target, changes.clone()).await;
        assert!(found.contains(expected), "{changes}: {found}");
    }
}

fn trends(changes: Value) -> Value {
    with(
        json!({"kind": "TrendsQuery",
        "dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-05"}}),
        changes,
    )
}

#[tokio::test]
async fn box_plots() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let query = with(
        price("total"),
        json!({"trendsFilter": {"display": "BoxPlot"}}),
    );
    let answer = ask(&engine, &target, trends(query)).await.unwrap();
    let rows = answer.results.as_array().unwrap();
    assert_eq!(rows.len(), 5);
    // 20 and 6. "free" is not a number.
    let third = json!({"day": "2024-03-03", "label": "3-Mar-2024", "series_index": 0,
        "series_label": "buy - price", "count": 2, "min": 6, "p25": 9.5, "median": 13, "p75": 16.5,
        "max": 20, "mean": 13});
    assert_eq!(rows[2], third);
    let counts: Vec<_> = rows.iter().map(|row| row["count"].clone()).collect();
    assert_eq!(counts, [1, 0, 2, 0, 0]);
    // Two of the three sessions of 1 March have one event, and one has two hours.
    let session = json!({"series": [
        {"kind": "EventsNode", "event": "view", "custom_name": "V", "math_property": "$session_duration"},
        {"kind": "EventsNode", "math_property": "nope", "math_property_type": "session_properties"}],
        "trendsFilter": {"display": "BoxPlot"}});
    let error = ask(&engine, &target, trends(session.clone()))
        .await
        .unwrap_err();
    assert!(error.contains("no number `nope`"), "{error}");
    let mut session = session;
    session["series"].as_array_mut().unwrap().pop();
    let answer = ask(&engine, &target, trends(session)).await.unwrap();
    let first = json!({"day": "2024-03-01", "label": "1-Mar-2024", "series_index": 0,
        "series_label": "V - $session_duration", "count": 3, "min": 0, "p25": 0, "median": 0,
        "p75": 3600, "max": 7200, "mean": 2400});
    assert_eq!(answer.results[0], first);
}

/// Cells as day/hour=number, then the days, the hours and the total.
fn week(map: &Value) -> String {
    let list = |name: &str| {
        let list = map[name].as_array().unwrap().iter().map(|cell| {
            let place = [&cell["row"], &cell["column"]];
            let place = place.into_iter().filter(|place| !place.is_null());
            let place: Vec<_> = place.map(Value::to_string).collect();
            format!("{}={}", place.join("/"), cell["value"])
        });
        list.collect::<Vec<_>>().join(" ")
    };
    let sums = [list("rowAggregations"), list("columnAggregations")];
    format!(
        "{} | {} | {}",
        list("data"),
        sums.join(" | "),
        map["allAggregations"]
    )
}

#[tokio::test]
async fn hours_of_the_week() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let all = |filter: Value| json!({"series": [{"kind": "EventsNode", "math": "dau"}], "calendarHeatmapFilter": filter});
    for (change, expected) in [
        // 1 March was a Friday. The first one is 23:30 in UTC, the day before.
        (
            views("total"),
            "2/23=1 5/0=1 5/11=1 5/12=1 7/11=1 | 2=1 5=3 7=1 | 0=1 11=2 12=1 23=1 | 5",
        ),
        (
            views("dau"),
            "2/23=1 5/0=1 5/11=1 5/12=1 7/11=1 | 2=1 5=2 7=1 | 0=1 11=1 12=1 23=1 | 2",
        ),
        (
            all(json!({})),
            "2/23=1 5/0=1 5/11=1 5/12=1 5/13=1 7/11=1 7/13=1 7/14=1 7/15=1 | 2=1 5=2 7=2 | \
             0=1 11=1 12=1 13=1 14=1 15=1 23=1 | 2",
        ),
        // Of the buys, only the first of Bob begins a session.
        (
            all(json!({"bucketBySessionStart": true})),
            "2/23=1 5/0=1 5/11=1 5/12=1 7/11=1 7/14=1 | 2=1 5=2 7=2 | \
             0=1 11=1 12=1 14=1 23=1 | 2",
        ),
        (
            with(
                views("total"),
                json!({"conversionGoal": {"customEventName": "buy"}}),
            ),
            "5/13=1 7/13=1 7/14=1 7/15=1 | 5=1 7=3 | 13=2 14=1 15=1 | 4",
        ),
        (
            json!({"series": [{"kind": "EventsNode", "event": "none"}]}),
            " |  |  | 0",
        ),
    ] {
        let shown = json!({"trendsFilter": {"display": "CalendarHeatmap"}});
        let query = trends(with(change.clone(), shown));
        let answer = ask(&engine, &target, query.clone()).await.unwrap();
        let line = &answer.results[0];
        assert_eq!(week(&line["calendar_heatmap_data"]), expected, "{change}");
        assert_eq!(
            line["aggregated_value"],
            line["calendar_heatmap_data"]["allAggregations"]
        );
        let alone = with(query, json!({"kind": "CalendarHeatmapQuery"}));
        let answer = ask(&engine, &target, alone).await.unwrap();
        assert_eq!(week(&answer.results), expected, "{change}");
    }
    let flat = json!({"trendsFilter": {"display": "TwoDimensionalHeatmap"}});
    assert_eq!(
        lines(&engine, &target, flat).await,
        "view [3,0,1,0,1] 5",
        "as a line, like PostHog"
    );
}

#[tokio::test]
async fn currencies() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let day = "toDateTime('2024-03-01 12:00:00')";
    // On 1 March 2024, a dollar was 0.9248 EUR or 0.7909 GBP.
    for (call, expected) in [
        (format!("'EUR', 'USD', 100, {day}"), json!(108.1315)),
        (format!("'EUR', 'GBP', '100', {day}"), json!(85.5212)),
        (format!("'USD', 'EUR', 100, {day}"), json!(92.48)),
        (format!("'XXX', 'EUR', 100, {day}"), json!(0.0)),
        (format!("NULL, 'EUR', 100, {day}"), json!(0.0)),
        (format!("'XXX', 'XXX', 100, {day}"), json!(100.0)),
        (format!("'EUR', 'USD', NULL, {day}"), json!(null)),
        // The last of the old rates is 0.9621, and the first of the new ones 0.9625566.
        (
            "'EUR', 'USD', 100, toDate('2024-12-31')".into(),
            json!(103.9393),
        ),
        (
            "'EUR', 'USD', 100, toDate('2025-01-01')".into(),
            json!(103.89),
        ),
        // The first rate is of 2000.
        ("'EUR', 'USD', 100, toDate('1999-12-31')".into(), json!(0.0)),
    ] {
        let text = format!("SELECT round(convertCurrency({call}), 4)");
        let sql = json!({"kind": "HogQLQuery", "query": text});
        let answer = ask(&engine, &target, sql).await.unwrap();
        assert_eq!(
            answer.results[0][0].as_f64(),
            expected.as_f64(),
            "{call}: {}",
            answer.results
        );
    }
    // Days after the last rate have that one.
    let day = |days| {
        let day = app_core::schema::exchange_rates_until() + chrono::Duration::days(days);
        format!("convertCurrency('EUR', 'USD', 1, toDate('{day}'))")
    };
    let text = format!("SELECT {}, {}, {}", day(0), day(1), day(4000));
    let sql = json!({"kind": "HogQLQuery", "query": text});
    let row = ask(&engine, &target, sql).await.unwrap().results[0].clone();
    assert!(row[0].as_f64().unwrap() > 0.1, "{row}");
    assert_eq!([&row[1], &row[2]], [&row[0], &row[0]]);
    let sums = async |currency: Value| {
        let mut query = price("sum");
        query["series"][0]["math_property_revenue_currency"] = currency;
        let answer = ask(&engine, &target, trends(query)).await.unwrap();
        let data = answer.results[0]["data"].as_array().unwrap().iter();
        data.map(|value| (value.as_f64().unwrap() * 100.0).round() / 100.0)
            .collect::<Vec<_>>()
    };
    let dollars = [10.0, 0.0, 26.0, 0.0, 0.0];
    assert_eq!(sums(json!({"static": "USD"})).await, dollars);
    let euros = [10.81, 0.0, 28.11, 0.0, 0.0];
    assert_eq!(sums(json!({"static": "EUR"})).await, euros);
    // Its values are no currencies.
    assert_eq!(sums(json!({"property": "$browser"})).await, [0.0; 5]);
}

#[tokio::test]
async fn people_who_did_something() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let did = |more: Value| {
        let filter = json!({"type": "behavioral", "key": "buy", "value": "performed_event_multiple",
            "explicit_datetime": "2024-03-01", "explicit_datetime_to": "2024-03-03T14:30:00"});
        json!({"properties": [with(filter, more)]})
    };
    // In that time Ann bought twice and Bob once.
    for (more, expected) in [
        (
            json!({"operator": "gte", "operator_value": 2}),
            "view [2,0,1,0,0] 3",
        ),
        (
            json!({"operator": "gte", "operator_value": "2", "negation": true}),
            "view [1,0,0,0,1] 2",
        ),
        (json!({"operator_value": 1}), "view [1,0,0,0,1] 2"),
        (json!({"value": "performed_event"}), "view [3,0,1,0,1] 5"),
        (
            json!({"value": "performed_event",
                "event_filters": [{"key": "price", "operator": "gt", "value": 15}]}),
            "view [2,0,1,0,0] 3",
        ),
        // All of it is long ago.
        (
            json!({"value": "performed_event", "explicit_datetime": null,
                "explicit_datetime_to": null, "time_value": 30, "time_interval": "day"}),
            "view [0,0,0,0,0] 0",
        ),
    ] {
        let found = lines(&engine, &target, did(more.clone())).await;
        assert_eq!(found, expected, "{more}");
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

/// Every text that an insight gives can be run as SQL by itself.
#[tokio::test]
async fn an_insight_as_sql() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let series =
        json!([{"kind": "EventsNode", "event": "view"}, {"kind": "EventsNode", "event": "buy"}]);
    let range = json!({"date_from": "2024-03-01", "date_to": "2024-03-05"});
    let entity = json!({"id": "view", "type": "events"});
    let one = json!([series[0]]);
    for source in [
        json!({"kind": "TrendsQuery", "series": series}),
        json!({"kind": "TrendsQuery", "series": series,
            "breakdownFilter": {"breakdown": "$browser", "breakdown_type": "event"}}),
        json!({"kind": "FunnelsQuery", "series": series}),
        json!({"kind": "LifecycleQuery", "series": one}),
        json!({"kind": "StickinessQuery", "series": one}),
        json!({"kind": "RetentionQuery", "retentionFilter": {"period": "Day", "totalIntervals": 4,
            "targetEntity": entity, "returningEntity": entity}}),
    ] {
        let source = with(source, json!({"dateRange": range}));
        let query = json!({"kind": "InsightSqlQuery", "source": {"kind": "InsightVizNode", "source": source}});
        let answer = ask(&engine, &target, query).await.unwrap();
        let texts = answer.results.as_array().unwrap();
        assert!(!texts.is_empty(), "{source}");
        for text in texts {
            let sql = json!({"kind": "HogQLQuery", "query": text});
            let rows = ask(&engine, &target, sql).await;
            assert!(rows.is_ok(), "{text}: {}", rows.unwrap_err());
        }
    }
    let sql = json!({"kind": "HogQLQuery", "query": "SELECT 1"});
    let wrong = ask(
        &engine,
        &target,
        json!({"kind": "InsightSqlQuery", "source": sql}),
    )
    .await;
    assert!(wrong.unwrap_err().contains("have no SQL"));
}
