//! The people behind the numbers of trends and funnels.
#![allow(clippy::unwrap_used)]

mod common;

use app_core::context::Context;
use app_core::query::{Freshness, QueryEngine as _, QueryRequest, QueryResponse};
use app_query::engine::{Engine, Target};
use common::{event, insert, insight_engine, person, with};
use serde_json::{Value, json};
use uuid::Uuid;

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

/// The numbers of the persons, and the second column.
async fn list(engine: &Engine, target: &Target, source: Value, more: Value) -> String {
    let query = with(
        json!({"kind": "ActorsQuery", "select": ["id", "event_count"], "source": source}),
        more,
    );
    let answer = match ask(engine, target, query).await {
        Ok(answer) => answer,
        Err(error) => return error,
    };
    let rows = answer.results.as_array().unwrap().iter().map(|row| {
        let id = row[0].as_str().unwrap_or_default();
        let id = match id.parse::<Uuid>() {
            Ok(id) => (id.as_u128() - person(0).as_u128()).to_string(),
            Err(_) => id.to_owned(),
        };
        match row.get(1) {
            Some(more) if !more.is_null() => format!("{id}={more}"),
            _ => id,
        }
    });
    let rows: Vec<_> = rows.collect();
    format!(
        "{}{}",
        rows.join(" "),
        if answer.has_more { " …" } else { "" }
    )
}

/// In Berlin, on 1 March: 1 and 2 view, 1 twice. On 2 March: 2 and 3 view. 1 buys on
/// both days, 3 only on the second. 1 views first in February.
async fn setup(context: &Context) -> (Engine, Target) {
    let (engine, target) = insight_engine(context, |team| {
        team.timezone = "Europe/Berlin".into();
    })
    .await;
    let team = target.team.id;
    let row = |who: u128, name: &str, time: &str, browser: &str| {
        let time = format!("2024-{time}:00");
        let row = event(
            team,
            name,
            &format!("d{who}"),
            &time,
            json!({"$browser": browser}),
        );
        let session = format!("s{who}-{}", &time[5..10]);
        with(
            row,
            json!({"person_id": person(who), "group_0": format!("g{}", who % 2), "session_id": session}),
        )
    };
    let rows = vec![
        row(1, "view", "02-10 10:00", "Chrome"),
        // The first minutes of 1 March in Berlin.
        row(1, "view", "02-29 23:10", "Chrome"),
        row(1, "view", "03-01 10:00", "Chrome"),
        row(2, "view", "03-01 11:00", "Safari"),
        row(1, "buy", "03-01 12:00", "Chrome"),
        row(2, "view", "03-02 10:00", "Safari"),
        row(3, "view", "03-02 11:00", ""),
        row(1, "buy", "03-02 12:00", "Chrome"),
        row(3, "buy", "03-02 13:00", "Chrome"),
        row(3, "view", "03-02 23:10", "Chrome"),
    ];
    insert(&context.clickhouse, "events", &rows).await;
    let known = |who: u128, name: &str| {
        json!({"team_id": team, "id": person(who), "is_identified": true,
            "properties": json!({"email": format!("{name}@example.com"), "name": name}).to_string(),
            "created_at": format!("2024-01-0{who} 00:00:00"), "version": 1, "is_deleted": 0})
    };
    insert(
        &context.clickhouse,
        "persons",
        &[known(1, "ann"), known(2, "bob")],
    )
    .await;
    (engine, target)
}

fn trends(more: Value) -> Value {
    let query = json!({"kind": "TrendsQuery",
        "dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-02"},
        "series": [{"kind": "EventsNode", "event": "view"}]});
    with(query, more)
}

fn point(source: Value, more: Value) -> Value {
    with(
        json!({"kind": "InsightActorsQuery", "source": source}),
        more,
    )
}

fn math(math: &str) -> Value {
    json!({"series": [{"kind": "EventsNode", "event": "view", "math": math, "math_group_type_index": 0}]})
}

#[tokio::test]
async fn persons_of_trends() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let browser = json!({"breakdownFilter": {"breakdown": "$browser", "breakdown_type": "event"}});
    let none = "$$_posthog_breakdown_null_$$";
    let other = "$$_posthog_breakdown_other_$$";
    let only_one = json!({"breakdownFilter":
        {"breakdown": "$browser", "breakdown_type": "event", "breakdown_limit": 1}});
    let total = |own: Value| with(own, json!({"trendsFilter": {"display": "BoldNumber"}}));
    let compared = json!({"dateRange": {"date_from": "2024-03-02", "date_to": "2024-03-02"},
        "compareFilter": {"compare": true}});
    let first = || json!({"day": "2024-03-01"});
    let cases = [
        (json!({}), first(), "1=2 2=1"),
        (
            json!({}),
            json!({"day": "2024-03-02T00:00:00+01:00"}),
            "2=1 3=1",
        ),
        (
            json!({}),
            json!({"day": "2024-03-02", "series": 1}),
            "no such series",
        ),
        (json!({}), json!({}), "Choose the day"),
        (total(json!({})), json!({}), "1=2 2=2 3=1"),
        (
            browser.clone(),
            json!({"day": "2024-03-01", "breakdown": "Safari"}),
            "2=1",
        ),
        (
            browser.clone(),
            json!({"day": "2024-03-02", "breakdown": none}),
            "3=1",
        ),
        // Not those of Chrome, which has a line of its own.
        (
            only_one.clone(),
            json!({"day": "2024-03-01", "breakdown": other}),
            "2=1",
        ),
        (
            with(
                only_one,
                json!({"series": [{"kind": "EventsNode", "event": "view"}, {"kind": "EventsNode", "event": "view"}],
                    "trendsFilter": {"formula": "A + B"}}),
            ),
            json!({"day": "2024-03-01", "breakdown": other}),
            "2=1",
        ),
        (
            compared,
            json!({"day": "2024-03-02", "compare": "previous"}),
            "1=2 2=1",
        ),
        (math("first_time_for_user"), first(), "2=1"),
        (
            math("first_time_for_user"),
            json!({"day": "2024-03-01", "includeRecordings": true}),
            "2=1",
        ),
        (
            math("weekly_active"),
            json!({"day": "2024-03-02"}),
            "g0=2 g1=3",
        ),
        (
            json!({"series": [{"kind": "EventsNode", "event": "view", "math": "weekly_active"}]}),
            json!({"day": "2024-03-02"}),
            "1=2 2=2 3=1",
        ),
        (math("unique_group"), first(), "g0=1 g1=2"),
        (
            json!({"interval": "hour"}),
            json!({"day": "2024-03-01 11:00:00"}),
            "1=1",
        ),
    ];
    for (change, own, expected) in cases {
        let source = point(trends(change.clone()), own.clone());
        let found = list(&engine, &target, source, json!({})).await;
        match expected.contains('=') {
            true => assert_eq!(found, expected, "{change} {own}"),
            false => assert!(found.contains(expected), "{change} {own}: {found}"),
        }
    }

    let source = || point(trends(json!({})), first());
    for (more, expected) in [
        (
            json!({"orderBy": ["event_count DESC"], "limit": 1}),
            "1=2 …",
        ),
        (
            json!({"orderBy": ["event_count"], "limit": 1, "offset": 1}),
            "1=2",
        ),
        (json!({"search": "BOB"}), "2=1"),
        (json!({"search": "d1"}), "1=2"),
        (json!({"search": "%"}), ""),
        (
            json!({"select": ["id", "properties.name"], "orderBy": ["created_at DESC"]}),
            r#"2="bob" 1="ann""#,
        ),
        (json!({"orderBy": ["person DESC"]}), "2=1 1=2"),
        (
            json!({"properties": [{"key": "name", "type": "person", "value": "ann"}]}),
            "1=2",
        ),
    ] {
        assert_eq!(
            list(&engine, &target, source(), more.clone()).await,
            expected,
            "{more}"
        );
    }

    // Nobody of another team.
    let (_, other) = insight_engine(&context, |_| {}).await;
    let engine = common::engine_of(&context, &other.team);
    assert_eq!(list(&engine, &other, source(), json!({})).await, "");
}

#[tokio::test]
async fn persons_of_funnels() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let funnel = |more: Value| {
        with(
            json!({"kind": "FunnelsQuery", "dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-02"},
                "series": [{"kind": "EventsNode", "event": "view"}, {"kind": "EventsNode", "event": "buy"}]}),
            more,
        )
    };
    let of = |change: Value, own: Value| {
        with(
            json!({"kind": "FunnelsActorsQuery", "source": funnel(change)}),
            own,
        )
    };
    let browser = json!({"breakdownFilter": {"breakdown": "$browser", "breakdown_type": "event"}});
    let trend = json!({"funnelsFilter": {"funnelVizType": "trends"}});
    let entered = |day: &str, drop: bool| json!({"funnelTrendsEntrancePeriodStart": day, "funnelTrendsDropOff": drop});
    for (change, own, expected) in [
        (json!({}), json!({"funnelStep": 1}), "1 2 3"),
        (json!({}), json!({"funnelStep": 2}), "1 3"),
        (json!({}), json!({"funnelStep": -2}), "2"),
        (
            json!({}),
            json!({"funnelStep": -1}),
            "does not have this step",
        ),
        (
            json!({}),
            json!({"funnelStep": 3}),
            "does not have this step",
        ),
        (json!({}), json!({}), "Choose a step"),
        (browser.clone(), json!({"funnelStep": 1}), "1 2 3"),
        (
            browser.clone(),
            json!({"funnelStep": 1, "funnelStepBreakdown": ["Chrome"]}),
            "1 3",
        ),
        (
            browser.clone(),
            json!({"funnelStep": -2, "funnelStepBreakdown": "Safari"}),
            "2",
        ),
        (
            json!({"aggregation_group_type_index": 0}),
            json!({"funnelStep": 2}),
            "g1",
        ),
        (trend.clone(), entered("2024-03-01", false), "1"),
        (trend.clone(), entered("2024-03-01 00:00:00", true), "2"),
        (trend, entered("2024-03-05", true), "does not have this day"),
    ] {
        let found = list(&engine, &target, of(change.clone(), own.clone()), json!({})).await;
        match expected.contains("have") || expected.contains("Choose") {
            true => assert!(found.contains(expected), "{change} {own}: {found}"),
            false => assert_eq!(found, expected, "{change} {own}"),
        }
    }
    let all = || of(json!({}), json!({"funnelStep": 1}));
    for (more, expected) in [
        (json!({"limit": 2}), "1 2 …"),
        (json!({"limit": 2, "offset": 2}), "3"),
        (json!({"search": "ann@"}), "1"),
        (
            json!({"select": ["id", "properties.name"]}),
            r#"1="ann" 2="bob" 3"#,
        ),
        (json!({"select": ["count()"]}), ""),
    ] {
        assert_eq!(
            list(&engine, &target, all(), more.clone()).await,
            expected,
            "{more}"
        );
    }
}

#[tokio::test]
async fn whole_actors() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let ann = || {
        json!({"id": person(1), "properties": {"email": "ann@example.com", "name": "ann"},
            "is_identified": true, "created_at": "2024-01-01T01:00:00+01:00",
            "last_seen_at": "2024-03-02T13:00:00+01:00", "distinct_ids": []})
    };
    let block = json!({"team_id": target.team.id, "session_id": "s1-03-01", "block_id": Uuid::new_v4(),
        "first_timestamp": "2024-03-01 10:00:00", "last_timestamp": "2024-03-01 10:10:00",
        "expires_at": "2100-01-01 00:00:00", "version": 1, "is_deleted": 0});
    insert(&context.clickhouse, "replay_blocks", &[block]).await;
    let source = point(
        trends(json!({})),
        json!({"day": "2024-03-01", "includeRecordings": true}),
    );
    let select = json!([
        "actor",
        "event_count",
        "event_distinct_ids",
        "matched_recordings",
        "person_display_name -- Person",
        "person.$delete"
    ]);
    let query = json!({"kind": "ActorsQuery", "source": source, "select": select, "orderBy": [], "limit": 1});
    let mut answer = ask(&engine, &target, query).await.unwrap();
    // One of the two sessions has a recording.
    let recordings = std::mem::replace(&mut answer.results[0][3], json!([]));
    assert_eq!(recordings.as_array().unwrap().len(), 1);
    assert_eq!(recordings[0]["session_id"], "s1-03-01");
    let events = recordings[0]["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["timestamp"], "2024-03-01T11:00:00+01:00");
    let step = json!({"kind": "FunnelsActorsQuery", "funnelStep": 1, "includeRecordings": true,
        "source": {"kind": "FunnelsQuery", "dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-01"},
            "series": [{"kind": "EventsNode", "event": "view", "properties": [
                {"key": "$session_id", "type": "event_metadata", "value": "s1-03-01"}]},
                {"kind": "EventsNode", "event": "buy"}]}});
    let query = json!({"kind": "ActorsQuery", "source": step, "select": ["matched_recordings"]});
    let of_step = ask(&engine, &target, query).await.unwrap().results;
    assert_eq!(of_step, json!([[recordings]]));
    assert_eq!(
        answer.results,
        json!([[ann(), 2, ["d1"], [], {"display_name": "ann@example.com", "id": person(1)}, 1]])
    );
    assert_eq!(answer.columns, serde_json::from_value(select).unwrap());
    assert_eq!(answer.more["missing_actors_count"], 0);

    // All persons, the newest first.
    let everyone = json!({"kind": "ActorsQuery", "select": ["id", "created_at"]});
    let answer = ask(&engine, &target, everyone).await.unwrap();
    assert_eq!(answer.results[0][0], json!(person(2)));
    assert_eq!(answer.results.as_array().unwrap().len(), 2);
    let count = json!({"kind": "ActorsQuery", "select": ["count()"]});
    assert_eq!(
        ask(&engine, &target, count).await.unwrap().results,
        json!([[2]])
    );

    let options = json!({"kind": "InsightActorsQueryOptions", "source": point(
        trends(json!({"breakdownFilter": {"breakdown": "$browser", "breakdown_type": "event"}})), json!({}))});
    let answer = ask(&engine, &target, options).await.unwrap();
    let more = serde_json::to_value(answer.more).unwrap();
    assert_eq!(
        more["day"],
        json!([{"label": "1-Mar-2024", "value": "2024-03-01T00:00:00+01:00"},
            {"label": "2-Mar-2024", "value": "2024-03-02T00:00:00+01:00"}])
    );
    assert_eq!(more["series"], json!([{"label": "view", "value": 0}]));
    let labels = more["breakdown"].as_array().unwrap().iter();
    let labels: Vec<_> = labels.map(|item| item["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["Chrome", "Safari", "None (i.e. no value)"]);
}

/// A tile counts with the filters of its dashboard, and lists the same people.
#[tokio::test]
async fn filters_of_a_dashboard() {
    let context = common::context().await;
    let (engine, target) = setup(&context).await;
    let source = trends(json!({}));
    let point = json!({"kind": "InsightActorsQuery", "day": "2024-03-01", "series": 0,
        "source": source});
    let chrome =
        json!([{"key": "$browser", "type": "event", "operator": "exact", "value": "Safari"}]);
    let later = json!({"date_from": "2024-02-10", "date_to": "2024-02-10"});
    for (day, filters, expected) in [
        ("2024-03-01", Value::Null, "1=2 2=1"),
        ("2024-03-01", json!({"properties": chrome}), "2=1"),
        ("2024-02-10", later, "1=1"),
    ] {
        let query = json!({"kind": "ActorsQuery", "select": ["id", "event_count"],
            "source": with(point.clone(), json!({"day": day}))});
        let request = QueryRequest {
            query,
            filters_override: Some(filters.clone()),
            variables_override: None,
            freshness: Freshness::Recalculate,
        };
        // What is kept as a cohort finds the same persons, without the dashboard.
        let kept = engine.with_overrides(&request).unwrap();
        let mut people = engine.people(target.team.id, &kept).await.unwrap().ids;
        people.sort();
        let answer = engine.run(target.team.id, request).await.unwrap();
        let mut rows: Vec<String> = answer
            .results
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let id: Uuid = row[0].as_str().unwrap().parse().unwrap();
                format!("{}={}", id.as_u128() - person(0).as_u128(), row[1])
            })
            .collect();
        rows.sort();
        assert_eq!(rows.join(" "), expected, "{day} {filters}");
        let listed: Vec<String> = expected
            .split(' ')
            .map(|row| person(row[..1].parse().unwrap()).to_string())
            .collect();
        assert_eq!(people, listed, "{day} {filters}");
    }
    let sql = json!({"kind": "HogQLQuery", "query": "SELECT person_id FROM events"});
    let request = QueryRequest {
        query: sql,
        filters_override: Some(json!({"date_from": "-7d"})),
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    assert!(engine.with_overrides(&request).is_err());
}
