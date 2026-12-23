//! Speed and memory of insights over 90 million events: six months at 15 million, from
//! 500,000 persons. Run it with `tools/test/insight-speed`, which starts a ClickHouse with
//! the limits of the real one.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::query::{Freshness, QueryEngine as _, QueryRequest};
use app_core::testing;
use chrono::Utc;
use futures::stream::{self, StreamExt as _};
use serde::Deserialize;
use serde_json::{Value, json};

const TEAM: TeamId = TeamId(900_001);
const PERSONS: u64 = 500_000;
const DAYS: i64 = 180;
const BATCH: u64 = 1_000_000;

fn number(name: &str, default: u64) -> u64 {
    let value = std::env::var(name).ok();
    value.map_or(default, |value| value.parse().unwrap())
}

async fn write(context: &Context, sql: &str, params: &[(&str, u64)]) {
    let mut statement = context.clickhouse.statement(sql).param("team", TEAM);
    for (name, value) in params {
        statement = statement.param(name, value);
    }
    statement
        .setting("max_execution_time", 1800)
        // These two filled 90 million events with 8 cores and 14 GB.
        .setting("min_insert_block_size_rows", number("BLOCK", 500_000))
        .setting("max_memory_usage", 2_500_000_000_u64)
        .execute()
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "slow"]
async fn fill() {
    let context = common::context().await;
    let total = number("EVENTS", 90_000_000);
    let seconds = (DAYS * 86_400) as u64;
    let start = Utc::now().timestamp() as u64 - seconds;
    let batches = stream::iter((0..total).step_by(BATCH as usize)).map(|from| {
        let context = &context;
        async move {
            let count = BATCH.min(total - from);
            let params = [
                ("from", from),
                ("count", count),
                ("total", total),
                ("start", start),
                ("seconds", seconds),
            ];
            write(context, include_str!("insight_speed.sql"), &params).await;
        }
    });
    let at_once = number("INSERTS", 8) as usize;
    batches.buffered(at_once).collect::<Vec<_>>().await;
    let persons = "INSERT INTO persons SELECT {team:Int64}, toUUID(concat('00000000-0000-4000-8000-', \
        leftPad(hex(number), 12, '0'))), concat('{\"email\":\"user-', toString(number), '@example.com\",\"plan\":\"', \
        ['free','free','free','pro','team'][1 + number % 5], '\"}'), true, \
        toDateTime64({start:UInt32} + cityHash64(number) % {seconds:UInt64}, 3, 'UTC'), 1, 0 FROM numbers({count:UInt64})";
    let params = [("start", start), ("seconds", seconds), ("count", PERSONS)];
    write(&context, persons, &params).await;
    // One in twenty has a second id that was merged into another person.
    let merged = "INSERT INTO person_overrides SELECT {team:Int64}, concat('user-', toString(number * 20)), \
        toUUID(concat('00000000-0000-4000-8000-', leftPad(hex(number * 20 + 1), 12, '0'))), 1, 0 FROM numbers({count:UInt64})";
    write(&context, merged, &[("count", PERSONS / 20)]).await;
    let groups = "INSERT INTO groups SELECT {team:Int64}, 0, concat('org-', toString(number)), \
        concat('{\"tier\":\"', ['gold','silver'][1 + number % 2], '\"}'), now(), 1, 0 FROM numbers(5000)";
    write(&context, groups, &[]).await;
}

/// The name, the query without its dates, and whether it needs long intervals.
fn insights() -> Vec<(&'static str, Value)> {
    let node = |event: &str| json!({"kind": "EventsNode", "event": event});
    let with = |mut node: Value, more: Value| {
        for (name, value) in more.as_object().unwrap() {
            node[name] = value.clone();
        }
        node
    };
    let trends =
        |series: Value, more: Value| with(json!({"kind": "TrendsQuery", "series": series}), more);
    let view = || node("$pageview");
    let math = |event: &str, math: &str| with(node(event), json!({"math": math}));
    let any = || json!({"kind": "EventsNode"});
    let by = |name: &str, kind: &str| json!({"breakdownFilter": {"breakdown": name, "breakdown_type": kind}});
    let entity = |event: &str| json!({"id": event, "type": "events"});
    let retention = |filter: Value| json!({"kind": "RetentionQuery", "retentionFilter": filter});
    let first = json!({"retentionType": "retention_first_time"});
    let kind = |kind: &str, node: Value| json!({"kind": kind, "series": [node]});
    let paths = |filter: Value| json!({"kind": "PathsQuery", "pathsFilter": filter});
    let price = json!({"math": "sum", "math_property": "price"});
    vec![
        ("trends count", trends(json!([view()]), json!({}))),
        ("trends any event", trends(json!([any()]), json!({}))),
        (
            "trends dau",
            trends(json!([math("$pageview", "dau")]), json!({})),
        ),
        (
            "trends wau",
            trends(json!([math("$pageview", "weekly_active")]), json!({})),
        ),
        (
            "trends mau",
            trends(json!([math("$pageview", "monthly_active")]), json!({})),
        ),
        (
            "trends sessions",
            trends(json!([math("$pageview", "unique_session")]), json!({})),
        ),
        (
            "trends sum",
            trends(json!([with(node("purchase"), price.clone())]), json!({})),
        ),
        (
            "trends first time",
            trends(json!([math("signed up", "first_time_for_user")]), json!({})),
        ),
        (
            "trends first view",
            trends(json!([math("$pageview", "first_time_for_user")]), json!({})),
        ),
        (
            "trends cumulative dau",
            trends(
                json!([math("$pageview", "dau")]),
                json!({"trendsFilter": {"display": "ActionsLineGraphCumulative"}}),
            ),
        ),
        (
            "trends formula",
            trends(
                json!([math("purchase", "dau"), math("$pageview", "dau")]),
                json!({"trendsFilter": {"formula": "A / B * 100"}}),
            ),
        ),
        (
            "trends compare",
            trends(
                json!([math("$pageview", "dau")]),
                json!({"compareFilter": {"compare": true}}),
            ),
        ),
        (
            "trends by browser",
            trends(json!([math("$pageview", "dau")]), by("$browser", "event")),
        ),
        (
            "trends by page",
            trends(json!([view()]), by("$pathname", "event")),
        ),
        (
            "trends by event property",
            trends(json!([math("$pageview", "dau")]), by("plan", "event")),
        ),
        (
            "trends by person",
            trends(json!([math("$pageview", "dau")]), by("plan", "person")),
        ),
        (
            "trends by group",
            trends(
                json!([view()]),
                json!({"breakdownFilter":
            {"breakdown": "tier", "breakdown_type": "group", "breakdown_group_type_index": 0}}),
            ),
        ),
        (
            "trends by session",
            trends(json!([view()]), by("$entry_pathname", "session")),
        ),
        (
            "trends session time",
            trends(
                json!([with(
                    view(),
                    json!({"math": "avg", "math_property": "$session_duration"})
                )]),
                json!({}),
            ),
        ),
        (
            "trends per person",
            trends(json!([math("$pageview", "avg_count_per_actor")]), json!({})),
        ),
        (
            "trends text filter",
            trends(
                json!([view()]),
                json!({"properties": [{"key": "$raw_user_agent", "operator": "icontains", "value": "Chrome/12", "type": "event"}]}),
            ),
        ),
        (
            "trends person filter",
            trends(
                json!([math("$pageview", "dau")]),
                json!({"properties": [{"key": "email", "operator": "icontains", "value": "99@", "type": "person"}]}),
            ),
        ),
        ("retention", retention(json!({}))),
        (
            "retention any event",
            retention(json!({"targetEntity": {"id": null, "type": "events"},
            "returningEntity": {"id": null, "type": "events"}})),
        ),
        ("retention first time", retention(first.clone())),
        (
            "retention sign-ups",
            retention(with(first, json!({"targetEntity": entity("signed up")}))),
        ),
        (
            "retention first ever",
            retention(json!({"retentionType": "retention_first_ever_occurrence"})),
        ),
        (
            "retention cumulative",
            retention(json!({"cumulative": true})),
        ),
        (
            "retention 24 hours",
            retention(json!({"timeWindowMode": "24_hour_windows"})),
        ),
        (
            "retention sum",
            retention(
                json!({"aggregationType": "sum", "aggregationProperty": "price",
            "returningEntity": entity("purchase")}),
            ),
        ),
        (
            "retention by browser",
            with(retention(json!({})), by("$browser", "event")),
        ),
        (
            "retention by person",
            with(retention(json!({})), by("plan", "person")),
        ),
        (
            "retention by session",
            with(retention(json!({})), by("$entry_pathname", "session")),
        ),
        (
            "funnel",
            json!({"kind": "FunnelsQuery", "series": [view(), node("item viewed"), node("purchase")]}),
        ),
        (
            "funnel by browser",
            with(
                json!({"kind": "FunnelsQuery", "series": [view(), node("item viewed")]}),
                by("$browser", "event"),
            ),
        ),
        ("lifecycle", kind("LifecycleQuery", view())),
        ("lifecycle any event", kind("LifecycleQuery", any())),
        ("stickiness", kind("StickinessQuery", view())),
        ("stickiness any event", kind("StickinessQuery", any())),
        (
            "paths pages",
            paths(json!({"includeEventTypes": ["$pageview"]})),
        ),
        ("paths any event", paths(json!({}))),
        (
            "paths from start",
            paths(
                json!({"includeEventTypes": ["$pageview"], "startPoint": "https://example.com/pricing"}),
            ),
        ),
        (
            "paths between",
            paths(json!({"startPoint": "https://example.com/pricing", "endPoint": "purchase"})),
        ),
        (
            "persons of retention",
            json!({"kind": "ActorsQuery", "select": ["person", "appearances"],
            "orderBy": ["length(appearances) DESC", "actor_id"],
            "source": {"kind": "InsightActorsQuery", "interval": 0, "source": retention(json!({}))}}),
        ),
        (
            "persons of stickiness",
            json!({"kind": "ActorsQuery", "select": ["person"],
            "source": {"kind": "InsightActorsQuery", "day": 1, "source": kind("StickinessQuery", view())}}),
        ),
        (
            "persons of paths",
            json!({"kind": "ActorsQuery", "select": ["person", "event_count"],
            "source": {"kind": "InsightActorsQuery", "source": paths(json!({"includeEventTypes": ["$pageview"],
                "pathStartKey": "1_https://example.com/pricing"}))}}),
        ),
    ]
}

/// Puts the dates and the interval into the insight, which can be inside others.
fn dated(mut query: Value, days: i64) -> Value {
    if query["source"].is_object() {
        query["source"] = dated(query["source"].take(), days);
        return query;
    }
    query["dateRange"] = json!({"date_from": format!("-{days}d")});
    let interval = if days > 60 { "week" } else { "day" };
    match query["kind"].as_str() {
        Some("RetentionQuery") => {
            query["retentionFilter"]["period"] = if days > 60 { "Week" } else { "Day" }.into();
            query["retentionFilter"]["totalIntervals"] = json!(if days > 60 { 11 } else { 7 });
        }
        Some("PathsQuery" | "FunnelsQuery") => {}
        _ => query["interval"] = interval.into(),
    }
    query
}

#[derive(Deserialize)]
struct Cost {
    memory: u64,
    bytes: u64,
    rows: u64,
}

#[tokio::test]
#[ignore = "slow"]
async fn measure() {
    let context = common::context().await;
    let mut team = testing::new_team(&context).await;
    team.id = TEAM;
    team.person_properties_current = std::env::var("CURRENT_PERSONS").is_ok();
    let engine = common::engine_of(&context, &team);
    let only = std::env::var("ONLY").unwrap_or_default();
    let ranges = std::env::var("RANGES").unwrap_or_else(|_| "7,30,180".to_owned());
    println!(
        "{:<28}{:>5}{:>8}{:>9}{:>9}{:>9}",
        "insight", "days", "ms", "MB used", "GB read", "M rows"
    );
    for days in ranges.split(',').map(|days| days.parse().unwrap()) {
        for (name, query) in insights() {
            if !name.contains(&only) {
                continue;
            }
            let since = Utc::now().format("%Y-%m-%d %H:%M:%S%.6f").to_string();
            let start = Instant::now();
            let request = QueryRequest {
                query: dated(query, days),
                filters_override: None,
                variables_override: None,
                freshness: Freshness::Recalculate,
            };
            let result = engine.run(TEAM, request).await;
            let ms = start.elapsed().as_millis();
            write(&context, "SYSTEM FLUSH LOGS query_log", &[]).await;
            let cost = context.clickhouse.statement(
                "SELECT toUInt64(max(memory_usage)) AS memory, toUInt64(sum(read_bytes)) AS bytes, toUInt64(sum(read_rows)) AS rows \
                 FROM system.query_log WHERE event_date >= today() - 1 AND type != 'QueryStart' \
                 AND query LIKE '%FORMAT JSONCompact' AND event_time_microseconds >= {since:DateTime64(6, 'UTC')} \
                 SETTINGS output_format_json_quote_64bit_integers = 0",
            );
            let cost = cost.param("since", since).rows::<Cost>().await.unwrap();
            let cost = &cost[0];
            let note = match result {
                Ok(_) if ms > 5000 => "SLOW".to_owned(),
                Ok(_) => String::new(),
                Err(ApiError::Invalid { detail, .. }) => format!("FAILED {detail}"),
                Err(error) => format!("FAILED {error:?}"),
            };
            println!(
                "{name:<28}{days:>5}{ms:>8}{:>9}{:>9.2}{:>9.1}  {note}",
                cost.memory / 1_000_000,
                cost.bytes as f64 / 1e9,
                cost.rows as f64 / 1e6,
            );
        }
    }
}

/// The tiles of a dashboard, all of which load at once.
const TILES: [&str; 20] = [
    "trends count",
    "trends any event",
    "trends dau",
    "trends wau",
    "trends sessions",
    "trends sum",
    "trends formula",
    "trends compare",
    "trends by browser",
    "trends by page",
    "trends by person",
    "trends session time",
    "trends text filter",
    "retention",
    "retention by browser",
    "funnel",
    "funnel by browser",
    "lifecycle",
    "stickiness",
    "paths pages",
];

struct Phase {
    name: &'static str,
    /// The days of the dashboard of each person.
    people: Vec<i64>,
    freshness: Freshness,
}

/// Five people open dashboards while 100 events come in every second. Prints what they
/// waited, and fails if a query failed or if the events had to wait.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "slow"]
async fn load() {
    let context = Arc::new(common::context().await);
    let mut team = testing::new_team(&context).await;
    team.id = TEAM;
    let engine = Arc::new(common::engine_of(&context, &team));
    let stop = tokio_util::sync::CancellationToken::new();
    let intake = tokio::spawn({
        let (context, stop) = (context.clone(), stop.clone());
        async move {
            let mut waits = vec![];
            let mut clock = tokio::time::interval(Duration::from_secs(1));
            while !stop.is_cancelled() {
                clock.tick().await;
                let now = Utc::now().format("%Y-%m-%d %H:%M:%S%.6f").to_string();
                let rows: Vec<Value> = (0..100)
                    .map(|n| {
                        let who = format!("user-{n}");
                        common::event(TEAM, "$pageview", &who, &now, json!({"$browser": "Chrome"}))
                    })
                    .collect();
                let start = Instant::now();
                common::insert(&context.clickhouse, "events", &rows).await;
                waits.push(start.elapsed().as_millis());
            }
            waits
        }
    });
    let cached = Freshness::CacheAllowed;
    let phases = [
        ("one person", vec![30], cached),
        ("the same for five", vec![7; 5], cached),
        ("the same again", vec![7; 5], cached),
        ("all recalculate", vec![7; 5], Freshness::Recalculate),
        ("each their own", vec![7, 14, 30, 60, 90], cached),
        ("each their own again", vec![7, 14, 30, 60, 90], cached),
    ];
    println!(
        "{:<24}{:>6}{:>7}{:>8}{:>9}{:>9}{:>9}{:>9}{:>9}",
        "phase", "tiles", "cached", "failed", "queries", "MB used", "p50 ms", "p95 ms", "all ms"
    );
    let mut failures = 0;
    for (name, people, freshness) in phases {
        let phase = Phase {
            name,
            people,
            freshness,
        };
        failures += run_phase(&context, &engine, phase).await;
    }
    // A small question during a large dashboard.
    let busy = tokio::spawn({
        let engine = engine.clone();
        async move { tiles(&engine, 45, 0, Freshness::Recalculate).await }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    let start = Instant::now();
    let small = json!({"kind": "HogQLQuery", "query": "SELECT count() FROM events WHERE timestamp > now() - toIntervalHour(1)"});
    let answer = engine
        .run(TEAM, request(small, Freshness::Recalculate))
        .await;
    println!(
        "small question of another: {} ms, {}",
        start.elapsed().as_millis(),
        answer.is_ok()
    );
    busy.await.unwrap();
    stop.cancel();
    let mut waits = intake.await.unwrap();
    waits.sort_unstable();
    let at = |share: f64| waits[((waits.len() - 1) as f64 * share) as usize];
    println!(
        "events: {} inserts, p50 {} ms, p95 {} ms, p99 {} ms, most {} ms",
        waits.len(),
        at(0.5),
        at(0.95),
        at(0.99),
        at(1.0)
    );
    assert_eq!(failures, 0, "queries failed");
    assert!(at(0.99) < 5000, "events had to wait");
}

fn request(query: Value, freshness: Freshness) -> QueryRequest {
    QueryRequest {
        query,
        filters_override: None,
        variables_override: None,
        freshness,
    }
}

/// How long each tile took, whether it was kept, and what went wrong.
async fn tiles(
    engine: &app_query::engine::Engine,
    days: i64,
    person: usize,
    freshness: Freshness,
) -> Vec<(&'static str, u128, Result<bool, String>)> {
    let all = insights();
    let tiles = TILES.map(|name| {
        let (_, query) = all.iter().find(|(other, _)| *other == name).unwrap();
        let query = dated(query.clone(), days);
        async move {
            // Browsers do not send all at the same moment.
            tokio::time::sleep(Duration::from_millis(person as u64 * 20)).await;
            let start = Instant::now();
            let answer = engine.run(TEAM, request(query, freshness)).await;
            let answer = answer.map(|answer| answer.is_cached);
            let answer = answer.map_err(|error| format!("{error:?}"));
            (name, start.elapsed().as_millis(), answer)
        }
    });
    futures::future::join_all(tiles).await
}

async fn run_phase(
    context: &Context,
    engine: &Arc<app_query::engine::Engine>,
    phase: Phase,
) -> usize {
    let since = Utc::now().format("%Y-%m-%d %H:%M:%S%.6f").to_string();
    let start = Instant::now();
    let people = phase.people.iter().enumerate().map(|(person, days)| {
        let (engine, days, freshness) = (engine.clone(), *days, phase.freshness);
        tokio::spawn(async move { tiles(&engine, days, person, freshness).await })
    });
    let done: Vec<_> = futures::future::join_all(people).await;
    let all_ms = start.elapsed().as_millis();
    let done: Vec<_> = done.into_iter().flat_map(Result::unwrap).collect();
    write(context, "SYSTEM FLUSH LOGS query_log", &[]).await;
    let cost = context.clickhouse.statement(
        "SELECT toUInt64(max(memory_usage)) AS memory, toUInt64(count()) AS rows, toUInt64(sum(read_bytes)) AS bytes \
         FROM system.query_log WHERE event_date >= today() - 1 AND type != 'QueryStart' \
         AND query LIKE '%FORMAT JSONCompact%' AND event_time_microseconds >= {since:DateTime64(6, 'UTC')} \
         SETTINGS output_format_json_quote_64bit_integers = 0",
    );
    let cost = cost.param("since", since).rows::<Cost>().await.unwrap();
    let mut times: Vec<u128> = done.iter().map(|(_, ms, _)| *ms).collect();
    times.sort_unstable();
    let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize];
    let failed: Vec<_> = done
        .iter()
        .filter_map(|(name, ms, answer)| Some((name, ms, answer.as_ref().err()?)))
        .collect();
    println!(
        "{:<24}{:>6}{:>7}{:>8}{:>9}{:>9}{:>9}{:>9}{:>9}",
        phase.name,
        done.len(),
        done.iter()
            .filter(|(.., answer)| *answer == Ok(true))
            .count(),
        failed.len(),
        cost[0].rows,
        cost[0].memory / 1_000_000,
        at(0.5),
        at(0.95),
        all_ms
    );
    for (name, ms, error) in failed.iter().take(8) {
        println!("  {name} after {ms} ms: {error}");
    }
    if phase.people.len() == 1 {
        let mut slow = done.clone();
        slow.sort_unstable_by_key(|(_, ms, _)| std::cmp::Reverse(*ms));
        for (name, ms, _) in slow.iter().take(6) {
            println!("  {name}: {ms} ms");
        }
    }
    failed.len()
}
