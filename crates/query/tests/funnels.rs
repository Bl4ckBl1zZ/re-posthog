//! Funnels over a few events, with results worked out by hand.
#![allow(clippy::unwrap_used)]

mod common;

use app_core::context::Context;
use app_core::query::{Freshness, QueryEngine as _, QueryRequest, QueryResponse};
use app_query::engine::{Engine, Target};
use common::{event, insert, insight_engine, person, with};
use serde_json::{Value, json};

async fn ask(engine: &Engine, target: &Target, changes: Value) -> Result<QueryResponse, String> {
    let step = |event: &str| json!({"kind": "EventsNode", "event": event, "name": event});
    let query = json!({"kind": "FunnelsQuery",
        "dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-05"},
        "series": [step("view"), step("cart"), step("buy")]});
    let request = QueryRequest {
        query: with(query, changes),
        filters_override: None,
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    let answer = engine.run(target.team.id, request).await;
    answer.map_err(|error| format!("{error:?}"))
}

/// The people of each step, for each value of the breakdown.
async fn counts(engine: &Engine, target: &Target, changes: Value) -> String {
    let answer = match ask(engine, target, changes).await {
        Ok(answer) => answer,
        Err(error) => return error,
    };
    let steps = |list: &Vec<Value>| {
        let counts: Vec<_> = list.iter().map(|step| step["count"].to_string()).collect();
        let first = &list[0];
        let compare = first["compare_label"].as_str().unwrap_or_default();
        let label = first.get("breakdown").map(Value::to_string);
        format!(
            "{}{compare} {}",
            label.unwrap_or_default(),
            counts.join(" ")
        )
    };
    let list = answer.results.as_array().unwrap();
    match list.first() {
        Some(Value::Array(_)) => {
            let groups: Vec<_> = list
                .iter()
                .map(|one| steps(one.as_array().unwrap()))
                .collect();
            groups.join("; ")
        }
        Some(_) => list
            .chunks(3)
            .map(|part| steps(&part.to_vec()))
            .collect::<Vec<_>>()
            .join(";"),
        None => "nothing".to_owned(),
    }
}

/// In Berlin (UTC+1):
/// - 1 views, puts in the cart after 10 minutes and buys 20 minutes later.
/// - 2 views, does something else and puts in the cart after 20 minutes.
/// - 3 views, puts in the cart after 30 minutes and buys 3 days later.
/// - 4 puts in the cart, views an hour later and buys an hour later.
/// - 5 only views, on 29 February in UTC.
async fn setup(context: &Context) -> (Engine, Target) {
    let (engine, target) = insight_engine(context, |team| {
        team.timezone = "Europe/Berlin".into();
    })
    .await;
    let team = target.team.id;
    let row = |who: u128, name: &str, time: &str, browser: Value| {
        let properties = json!({"$browser": browser});
        let row = event(
            team,
            name,
            &who.to_string(),
            &format!("2024-{time}:00"),
            properties,
        );
        with(
            row,
            json!({"person_id": person(who), "group_0": format!("g{}", who % 2)}),
        )
    };
    let (chrome, safari, firefox) = (json!("Chrome"), json!("Safari"), json!("Firefox"));
    let rows = vec![
        row(1, "view", "03-01 09:00", chrome.clone()),
        row(1, "cart", "03-01 09:10", chrome.clone()),
        row(1, "buy", "03-01 09:30", chrome.clone()),
        row(2, "view", "02-10 10:00", safari.clone()),
        row(2, "view", "03-01 10:00", safari.clone()),
        row(2, "other", "03-01 10:05", safari.clone()),
        row(2, "cart", "03-01 10:20", safari),
        row(3, "view", "03-02 08:00", json!(null)),
        row(3, "cart", "03-02 08:30", firefox.clone()),
        row(3, "buy", "03-05 08:30", firefox),
        row(4, "cart", "03-03 07:00", chrome.clone()),
        row(4, "view", "03-03 08:00", chrome.clone()),
        row(4, "buy", "03-03 09:00", chrome.clone()),
        row(5, "view", "02-29 23:30", chrome.clone()),
        // On 6 March in Berlin.
        row(5, "cart", "03-05 23:30", chrome),
    ];
    insert(&context.clickhouse, "events", &rows).await;
    (engine, target)
}

fn filter(filter: Value) -> Value {
    json!({"funnelsFilter": filter})
}

fn by(breakdown: Value, own: Value) -> Value {
    json!({"breakdownFilter": breakdown, "funnelsFilter": own})
}

fn series(own: [Value; 3]) -> Value {
    let [a, b, c] = own;
    let step = |event: &str, own| with(json!({"kind": "EventsNode", "event": event}), own);
    json!({"series": [step("view", a), step("cart", b), step("buy", c)]})
}

#[tokio::test]
async fn people_of_each_step() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let browser = || json!({"breakdown": "$browser", "breakdown_type": "event"});
    let without = |from: i64, to: i64| {
        filter(
            json!({"exclusions": [{"kind": "FunnelExclusionEventsNode", "event": "other",
            "funnelFromStep": from, "funnelToStep": to}]}),
        )
    };
    let previous = json!({"compareFilter": {"compare": true}});
    let cases = [
        (json!({}), " 5 3 2"),
        (
            filter(json!({"funnelWindowInterval": 1, "funnelWindowIntervalUnit": "day"})),
            " 5 3 1",
        ),
        // The end of the window belongs to it.
        (
            filter(json!({"funnelWindowInterval": 30, "funnelWindowIntervalUnit": "minute"})),
            " 5 3 1",
        ),
        (
            filter(json!({"funnelWindowInterval": 29, "funnelWindowIntervalUnit": "minute"})),
            " 5 2 0",
        ),
        (filter(json!({"funnelOrderType": "strict"})), " 5 2 2"),
        (filter(json!({"funnelOrderType": "unordered"})), " 5 4 3"),
        (without(0, 1), " 4 2 2"),
        (without(1, 2), " 5 3 2"),
        (json!({"aggregation_group_type_index": 0}), " 2 2 2"),
        (
            filter(json!({"funnelAggregateByHogQL": "distinct_id"})),
            " 5 3 2",
        ),
        (
            json!({"properties": [{"key": "$browser", "value": "Chrome", "type": "event"}]}),
            " 3 1 1",
        ),
        (
            json!({"dateRange": {"date_from": "2024-01-01", "date_to": "2024-01-05"}}),
            "nothing",
        ),
        // Saturday and Sunday.
        (
            json!({"dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-05", "daysOfWeek": [6, 7]}}),
            " 2 1 0",
        ),
        (
            by(browser(), json!({})),
            r#"["Chrome"] 3 1 1; ["Firefox"] 1 1 1; ["Safari"] 1 1 0"#,
        ),
        (
            by(
                browser(),
                json!({"breakdownAttributionType": "step", "breakdownAttributionValue": 0}),
            ),
            r#"["Chrome"] 3 1 1; [""] 1 1 1; ["Safari"] 1 1 0"#,
        ),
        // Only those who bought have a value.
        (
            by(
                browser(),
                json!({"breakdownAttributionType": "step", "breakdownAttributionValue": 2}),
            ),
            r#"["Chrome"] 2 1 1; ["Firefox"] 1 1 1"#,
        ),
        (
            by(browser(), json!({"breakdownAttributionType": "all_events"})),
            r#"["Chrome"] 3 1 1; ["Safari"] 1 1 0; [""] 1 0 0"#,
        ),
        (
            by(with(browser(), json!({"breakdown_limit": 1})), json!({})),
            r#"["Other"] 2 2 1; ["Chrome"] 3 1 1"#,
        ),
        (
            by(
                json!({"breakdown": ["$browser", "nothing"], "breakdown_type": "event"}),
                json!({}),
            ),
            r#"["Chrome",""] 3 1 1; ["Firefox",""] 1 1 1; ["Safari",""] 1 1 0"#,
        ),
        (previous.clone(), "current 5 3 2;previous 0 0 0"),
        (
            with(
                with(
                    previous,
                    by(with(browser(), json!({"breakdown_limit": 1})), json!({})),
                ),
                json!({"dateRange": {"date_from": "2024-03-03", "date_to": "2024-03-04"}}),
            ),
            r#"["Chrome"]current 1 0 0"#,
        ),
        (
            series([json!({}), json!({"optionalInFunnel": true}), json!({})]),
            " 5 3 3",
        ),
        (
            series([json!({"math": "first_time_for_user"}), json!({}), json!({})]),
            " 4 2 2",
        ),
        (
            json!({"series": [{"kind": "EventsNode", "event": "view"}]}),
            "at least two steps",
        ),
        (without(1, 1), "not valid"),
        (filter(json!({"funnelToStep": 3})), "between 1 and 2"),
        (
            filter(json!({"funnelWindowIntervalUnit": "year"})),
            "no unit `year`",
        ),
        (
            json!({"series": [{"kind": "ActionsNode", "id": 7}, {"kind": "EventsNode"}]}),
            "does not exist",
        ),
    ];
    for (change, expected) in cases {
        let found = counts(&engine, &target, change.clone()).await;
        match expected.starts_with([' ', '[', 'c']) || expected == "nothing" {
            true if change["compareFilter"].is_object() => {
                assert!(found.starts_with(expected), "{change}: {found}");
            }
            true => assert_eq!(found, expected, "{change}"),
            false => assert!(found.contains(expected), "{change}: {found}"),
        }
    }
    let (_, other) = insight_engine(&context, |_| {}).await;
    let engine = common::engine_of(&context, &other.team);
    assert_eq!(counts(&engine, &other, json!({})).await, "nothing");
}

#[tokio::test]
async fn whole_answers() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let answer = ask(&engine, &target, json!({})).await.unwrap();
    let step = |name: &str, order: i64, count: i64, average: Value, median: Value| {
        json!({"name": name, "custom_name": null, "order": order, "people": [], "count": count,
            "average_conversion_time": average, "median_conversion_time": median})
    };
    assert_eq!(
        answer.results,
        json!([
            step("view", 0, 5, json!(null), json!(null)),
            step("cart", 1, 3, json!(1200.0), json!(1200.0)),
            step("buy", 2, 2, json!(130_200.0), json!(130_200.0)),
        ])
    );
    assert_eq!(
        serde_json::to_value(&answer.more).unwrap(),
        json!({
            "resolved_date_range": {"date_from": "2024-03-01T00:00:00+01:00",
                "date_to": "2024-03-05T23:59:59.999999+01:00"},
            "total_median_conversion_time": 131_400.0,
        })
    );
    let unordered = filter(json!({"funnelOrderType": "unordered"}));
    let answer = ask(&engine, &target, unordered).await.unwrap();
    assert_eq!(
        answer.results[1],
        step("Completed 2 steps", 1, 4, json!(1800.0), json!(1500.0))
    );

    let trend = ask(&engine, &target, filter(json!({"funnelVizType": "trends"})));
    assert_eq!(
        trend.await.unwrap().results,
        json!([{
            "count": 5, "data": [33.33, 100, 0, 0, 0],
            "days": ["2024-03-01", "2024-03-02", "2024-03-03", "2024-03-04", "2024-03-05"],
            "labels": ["1-Mar-2024", "2-Mar-2024", "3-Mar-2024", "4-Mar-2024", "5-Mar-2024"],
            "reached_from_step_count": [3, 1, 1, 0, 0], "reached_to_step_count": [1, 1, 0, 0, 0],
        }])
    );
    // Only a chart of steps refuses this.
    for (kind, is_fine) in [
        ("steps", false),
        ("trends", true),
        ("time_to_convert", true),
    ] {
        let own = json!({"funnelVizType": kind, "funnelOrderType": "unordered",
            "breakdownAttributionType": "step", "breakdownAttributionValue": 1});
        let browser = json!({"breakdown": "$browser", "breakdown_type": "event"});
        let answer = ask(&engine, &target, by(browser, own)).await;
        assert_eq!(answer.is_ok(), is_fine, "{kind}: {answer:?}");
    }
    let nobody = json!({"funnelVizType": "time_to_convert", "funnelWindowInterval": 1,
        "funnelWindowIntervalUnit": "second"});
    let answer = ask(&engine, &target, filter(nobody)).await.unwrap();
    assert_eq!(
        answer.results,
        json!({"bins": [[0, 0], [60, 0]],
        "average_conversion_time": 0.0, "median_conversion_time": null})
    );
    let by_browser = by(
        json!({"breakdown": "$browser", "breakdown_type": "event"}),
        json!({"funnelVizType": "trends", "funnelToStep": 1}),
    );
    let trend = ask(&engine, &target, by_browser).await.unwrap().results;
    let lines = trend.as_array().unwrap().iter();
    let lines: Vec<_> = lines
        .map(|line| format!("{} {}", line["breakdown_value"], line["data"]))
        .collect();
    assert_eq!(
        lines,
        [
            r#"["Chrome"] [50,0,0,0,0]"#,
            r#"["Firefox"] [0,100,0,0,0]"#,
            r#"["Safari"] [100,0,0,0,0]"#
        ]
    );

    let time = |own: Value| filter(with(json!({"funnelVizType": "time_to_convert"}), own));
    let answer = ask(&engine, &target, time(json!({}))).await.unwrap();
    assert_eq!(
        answer.results,
        json!({"bins": [[1800, 1], [131_400, 0], [261_000, 1]],
            "average_conversion_time": 131_400.0, "median_conversion_time": 131_400.0})
    );
    let part = time(json!({"funnelFromStep": 0, "funnelToStep": 1, "binCount": 1}));
    let answer = ask(&engine, &target, part).await.unwrap();
    assert_eq!(
        answer.results["bins"],
        json!([[600, 2], [1800, 1]]),
        "{}",
        answer.results
    );
}
