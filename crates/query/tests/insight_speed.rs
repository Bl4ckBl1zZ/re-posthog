//! Speed and memory of insights over 90 million events: six months at 15 million, from
//! 500,000 persons. Run it with `tools/test/insight-speed`, which starts a ClickHouse with
//! the limits of the real one.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::{TeamId, UserId};
use app_core::query::{Freshness, QueryEngine as _, QueryRequest};
use app_core::testing;
use chrono::Utc;
use futures::stream::{self, StreamExt as _};
use serde::Deserialize;
use serde_json::{Value, json};

const TEAM: TeamId = TeamId(900_001);
const PERSONS: u64 = 500_000;
const DAYS: i64 = 180;
const BATCH: u64 = 500_000;
const INSERT: &str = include_str!("insight_speed.sql");

fn number(name: &str, default: u64) -> u64 {
    let value = std::env::var(name).ok();
    value.map_or(default, |value| value.parse().unwrap())
}

async fn write(context: &Context, sql: &str, params: &[(&str, u64)]) {
    try_write(context, sql, params).await.unwrap();
}

async fn try_write(
    context: &Context,
    sql: &str,
    params: &[(&str, u64)],
) -> Result<(), app_core::clickhouse::Error> {
    let mut statement = context.clickhouse.statement(sql).param("team", TEAM);
    for (name, value) in params {
        statement = statement.param(name, value);
    }
    statement
        // Whoever stops waiting sends it again, and then ClickHouse has two of them.
        .timeout(Duration::from_secs(1800))
        .setting("max_execution_time", 1800)
        // Whoever gives up sooner sends again what the server still works on.
        .timeout(Duration::from_secs(1800))
        // An insert holds 0.55 GB with blocks of 25,000 rows, and 1.3 GB or more with 100,000.
        .setting("max_block_size", 25_000)
        .setting("min_insert_block_size_rows", 25_000)
        .setting("max_memory_usage", 2_500_000_000_u64)
        .execute()
        .await?;
    Ok(())
}

#[derive(Deserialize)]
struct Filled {
    start: u64,
    batch: u64,
}

/// Goes on where the last one stopped. A batch that was stored in part is written again:
/// its events have the same ids, so they count once.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "slow"]
async fn fill() {
    let context = common::context().await;
    let total = number("EVENTS", 90_000_000);
    let seconds = (DAYS * 86_400) as u64;
    let table = "CREATE TABLE IF NOT EXISTS insight_speed_filled (start UInt64, batch UInt64) \
        ENGINE = MergeTree ORDER BY batch";
    write(&context, table, &[]).await;
    let filled = "SELECT start, batch FROM insight_speed_filled \
        SETTINGS output_format_json_quote_64bit_integers = 0";
    let filled = context.clickhouse.statement(filled);
    let filled: Vec<Filled> = filled.rows().await.unwrap();
    // Else the events of the older batches would be stored again.
    assert!(
        filled.iter().all(|one| one.batch.is_multiple_of(BATCH)),
        "this volume was filled in other batches: run insight-speed clean first"
    );
    let now = Utc::now().timestamp() as u64 - seconds;
    let start = filled.first().map_or(now, |one| one.start);
    let begin = Instant::now();
    let left = (0..total).step_by(BATCH as usize);
    let left = left.filter(|from| !filled.iter().any(|one| one.batch == *from));
    let batches = stream::iter(left).map(|from| {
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
            // Merges need memory too, and more at some times than at others.
            let mut tries = 0;
            while let Err(error) = try_write(context, INSERT, &params).await {
                tries += 1;
                println!("batch {from}, try {tries}: {error}");
                assert!(tries < 5, "it does not fit into the memory");
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
            let done = "INSERT INTO insight_speed_filled VALUES ({start:UInt64}, {from:UInt64})";
            write(context, done, &[("start", start), ("from", from)]).await;
            if (from + BATCH).is_multiple_of(10_000_000) {
                let millions = (from + BATCH) / 1_000_000;
                println!("{millions} million, {} s", begin.elapsed().as_secs());
            }
        }
    });
    let at_once = number("INSERTS", 3) as usize;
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
    let sql = |query: &str| json!({"kind": "HogQLQuery", "query": query});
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
        (
            "funnel strict",
            json!({"kind": "FunnelsQuery", "series": [view(), node("item viewed")],
                "funnelsFilter": {"funnelOrderType": "strict"}}),
        ),
        (
            "funnel trend",
            json!({"kind": "FunnelsQuery", "series": [view(), node("item viewed")],
                "funnelsFilter": {"funnelVizType": "trends"}}),
        ),
        (
            "funnel correlation events",
            json!({"kind": "FunnelCorrelationQuery", "funnelCorrelationType": "events",
                "source": {"kind": "FunnelsQuery", "series": [view(), node("purchase")]}}),
        ),
        (
            "funnel correlation persons",
            json!({"kind": "FunnelCorrelationQuery", "funnelCorrelationType": "properties",
                "funnelCorrelationNames": ["plan", "email"],
                "source": {"kind": "FunnelsQuery", "series": [view(), node("purchase")]}}),
        ),
        (
            "people of funnel correlation",
            json!({"kind": "ActorsQuery", "select": ["person"],
                "source": {"kind": "FunnelCorrelationActorsQuery",
                    "funnelCorrelationPersonConverted": true,
                    "funnelCorrelationPersonEntity": node("item viewed"),
                    "source": {"kind": "FunnelCorrelationQuery",
                        "source": {"kind": "FunnelsQuery", "series": [view(), node("purchase")]}}}}),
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
        (
            "typed newest",
            sql(
                "SELECT event, distinct_id, properties FROM events ORDER BY timestamp DESC LIMIT 100",
            ),
        ),
        (
            "typed newest star",
            sql("SELECT * FROM events ORDER BY timestamp DESC LIMIT 100"),
        ),
        (
            "typed newest person",
            sql(
                "SELECT event, person.properties.email FROM events ORDER BY timestamp DESC LIMIT 100",
            ),
        ),
        (
            "typed newest of event",
            sql("SELECT * FROM events WHERE event = 'signed up' ORDER BY timestamp DESC LIMIT 100"),
        ),
        (
            "typed newest of property",
            sql(
                "SELECT * FROM events WHERE properties.$browser = 'Edge' ORDER BY timestamp DESC LIMIT 100",
            ),
        ),
        (
            "typed newest of plan",
            sql(
                "SELECT * FROM events WHERE properties.plan = 'pro' ORDER BY timestamp DESC LIMIT 100",
            ),
        ),
        (
            "typed newest, page 11",
            sql("SELECT * FROM events ORDER BY timestamp DESC LIMIT 100 OFFSET 1000"),
        ),
        (
            "typed newest 5000",
            sql("SELECT event, timestamp FROM events ORDER BY timestamp DESC LIMIT 5000"),
        ),
        (
            "typed newest, too few",
            sql("SELECT * FROM events WHERE event = 'never' ORDER BY timestamp DESC LIMIT 100"),
        ),
        (
            "typed people by event",
            sql(
                "SELECT event, count(), uniq(person_id) FROM events GROUP BY event ORDER BY count() DESC",
            ),
        ),
        (
            "typed exact people by event",
            sql(
                "SELECT event, count(DISTINCT person_id) FROM events GROUP BY event ORDER BY event",
            ),
        ),
        (
            "typed count by event",
            sql("SELECT event, count() FROM events GROUP BY event ORDER BY event"),
        ),
    ]
}

/// Puts the dates and the interval into the insight, which can be inside others.
fn dated(mut query: Value, days: i64) -> Value {
    if query["source"].is_object() {
        query["source"] = dated(query["source"].take(), days);
        return query;
    }
    if query["kind"] == "HogQLQuery" {
        // It says itself what it reads.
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
    /// Not measured for many queries at once.
    #[serde(default)]
    cpu_ms: u64,
    memory: u64,
    bytes: u64,
    rows: u64,
}

/// ClickHouse writes the log only after it has given back the memory.
async fn cost_since(context: &Context, since: &str) -> Cost {
    let sql = "SELECT toUInt64(max(memory_usage)) AS memory, toUInt64(sum(read_bytes)) AS bytes, toUInt64(sum(read_rows)) AS rows, \
        intDiv(sum(ProfileEvents['OSCPUVirtualTimeMicroseconds']), 1000) AS cpu_ms \
        FROM system.query_log WHERE event_date >= today() - 1 AND type != 'QueryStart' \
        AND query LIKE '%FORMAT JSONCompact%' AND query NOT LIKE '%system.query_log%' \
        AND event_time_microseconds >= {since:DateTime64(6, 'UTC')} \
        SETTINGS output_format_json_quote_64bit_integers = 0";
    for _ in 0..20 {
        write(context, "SYSTEM FLUSH LOGS query_log", &[]).await;
        let cost = context.clickhouse.statement(sql).param("since", since);
        let cost = cost.rows::<Cost>().await.unwrap().remove(0);
        if cost.rows > 0 {
            return cost;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Cost {
        cpu_ms: 0,
        memory: 0,
        bytes: 0,
        rows: 0,
    }
}

#[tokio::test]
#[ignore = "slow"]
async fn measure() {
    let context = common::context().await;
    let mut team = testing::new_team(&context).await;
    team.id = TEAM;
    team.person_properties_current = std::env::var("CURRENT_PERSONS").is_ok();
    let engine = common::engine_of(&context, &team);
    // `KIND` and `SKIP` are the part, and `ONLY` is what somebody wants to see again.
    let words = |name: &str| -> Vec<String> {
        let words = std::env::var(name).unwrap_or_default();
        let words = words.split(',').filter(|word| !word.is_empty());
        words.map(str::to_owned).collect()
    };
    let (kind, skip, only) = (words("KIND"), words("SKIP"), words("ONLY"));
    let is_wanted = |name: &str| {
        let has = |words: &[String]| words.iter().any(|word| name.contains(word.as_str()));
        (kind.is_empty() || has(&kind)) && !has(&skip) && (only.is_empty() || has(&only))
    };
    let (begin, budget) = (
        Instant::now(),
        Duration::from_secs(60 * number("MINUTES", 1000)),
    );
    let ranges = std::env::var("RANGES").unwrap_or_else(|_| "7,30,180".to_owned());
    println!(
        "{:<28}{:>5}{:>8}{:>8}{:>9}{:>9}{:>9}",
        "insight", "days", "ms", "CPU ms", "MB used", "GB read", "M rows"
    );
    for days in ranges.split(',').map(|days| days.parse().unwrap()) {
        for (name, query) in insights() {
            if !is_wanted(name) {
                continue;
            }
            if begin.elapsed() > budget {
                println!("{name:<28}{days:>5}  not measured, the time is up");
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
            let cost = cost_since(&context, &since).await;
            let note = match result {
                Ok(_) if ms > 5000 => "SLOW".to_owned(),
                Ok(_) => String::new(),
                Err(ApiError::Invalid { detail, .. }) => format!("FAILED {detail}"),
                Err(error) => format!("FAILED {error:?}"),
            };
            println!(
                "{name:<28}{days:>5}{ms:>8}{:>8}{:>9}{:>9.2}{:>9.1}  {note}",
                cost.cpu_ms,
                cost.memory / 1_000_000,
                cost.bytes as f64 / 1e9,
                cost.rows as f64 / 1e6,
            );
        }
    }
    // Funnels, paths and correlation keep people here.
    println!("our own memory at most: {} MB", own_peak() / 1000);
}

/// In KB, since the process began.
fn own_peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find(|line| line.starts_with("VmHWM"));
    let number = line.and_then(|line| line.split_whitespace().nth(1));
    number
        .and_then(|text| text.parse().ok())
        .unwrap_or_default()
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
    let (waits, intake) = intake(context.clone(), 100);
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
    let other = Some(UserId(99));
    let answer = engine
        .run_for(TEAM, other, request(small, Freshness::Recalculate))
        .await;
    println!(
        "small question of another: {} ms, {}",
        start.elapsed().as_millis(),
        answer.is_ok()
    );
    busy.await.unwrap();
    intake.abort();
    let (mut waits, not_stored) = std::mem::take(&mut *waits.lock().unwrap());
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
    assert_eq!(not_stored, 0, "events were not stored");
    assert!(at(0.99) < 5000, "events had to wait");
}

/// The 20 tiles of a dashboard, alone and next to queries that read the whole JSON of six
/// months. Without, with, with and without, so that the order does not decide.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "slow"]
async fn long() {
    let context = common::context().await;
    let mut team = testing::new_team(&context).await;
    team.id = TEAM;
    let engine = Arc::new(common::engine_of(&context, &team));
    println!(
        "{:<10}{:>8}{:>9}{:>9}{:>9}{:>9}",
        "long one", "failed", "p50 ms", "p95 ms", "most ms", "all ms"
    );
    let mut failures = 0;
    for (round, is_next_to_one) in [false, true, true, false].into_iter().enumerate() {
        let long = is_next_to_one.then(|| {
            let engine = engine.clone();
            // One after the other, until the tiles are there.
            tokio::spawn(async move {
                let mut number = 0;
                loop {
                    number += 1;
                    let query = format!(
                        "SELECT count() FROM events WHERE properties.$insert_id = '{round} {number}' \
                         AND timestamp > now() - toIntervalDay(180)"
                    );
                    let query = json!({"kind": "HogQLQuery", "query": query});
                    let start = Instant::now();
                    let answer = engine.run(TEAM, request(query, Freshness::Recalculate)).await;
                    let answer = answer.map(|_| "done").map_err(|error| format!("{error:?}"));
                    println!("  long one after {} ms: {answer:?}", start.elapsed().as_millis());
                }
            })
        });
        // It must have its place first.
        tokio::time::sleep(Duration::from_secs(1)).await;
        let start = Instant::now();
        let done = tiles(&engine, 7, 0, Freshness::Recalculate).await;
        let all = start.elapsed().as_millis();
        if let Some(long) = long {
            assert!(!long.is_finished());
            long.abort();
        }
        let mut times: Vec<u128> = done.iter().map(|(_, ms, _)| *ms).collect();
        times.sort_unstable();
        let failed: Vec<_> = done.iter().filter(|(.., answer)| answer.is_err()).collect();
        println!(
            "{:<10}{:>8}{:>9}{:>9}{:>9}{all:>9}",
            if is_next_to_one { "yes" } else { "no" },
            failed.len(),
            times[times.len() / 2],
            times[times.len() * 95 / 100 - 1],
            times[times.len() - 1],
        );
        for (name, ms, answer) in &failed {
            println!("  {name} after {ms} ms: {answer:?}");
        }
        failures += failed.len();
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    assert_eq!(failures, 0, "queries failed");
}

/// The milliseconds of each insert so far, and how many failed.
type Waits = Arc<std::sync::Mutex<(Vec<u128>, usize)>>;

/// Stores this many events each second, in one insert, as the app does it.
fn intake(context: Arc<Context>, per_second: u64) -> (Waits, tokio::task::JoinHandle<()>) {
    let waits = Waits::default();
    let own = waits.clone();
    let task = tokio::spawn(async move {
        let mut clock = tokio::time::interval(Duration::from_secs(1));
        loop {
            clock.tick().await;
            let now = Utc::now().format("%Y-%m-%d %H:%M:%S%.6f").to_string();
            let rows = (0..per_second).map(|n| {
                let who = format!("user-{n}");
                let properties =
                    json!({"$browser": "Chrome", "$current_url": "https://example.com/"});
                common::event(TEAM, "$pageview", &who, &now, properties).to_string()
            });
            let rows = rows.collect::<Vec<_>>().join("\n");
            let insert = context
                .clickhouse
                .statement("INSERT INTO events FORMAT JSONEachRow")
                .setting("max_partitions_per_insert_block", 0)
                .setting("date_time_input_format", "best_effort");
            let start = Instant::now();
            let done = insert.insert(rows.into(), None).await;
            let mut waits = own.lock().unwrap();
            waits.0.push(start.elapsed().as_millis());
            if let Err(error) = &done {
                println!("  an insert failed: {error}");
            }
            waits.1 += usize::from(done.is_err());
        }
    });
    (waits, task)
}

/// How many queries of people run in ClickHouse.
async fn running(context: &Context) -> u64 {
    let sql = "SELECT count() FROM system.processes WHERE query LIKE '%FORMAT JSONCompact%' \
        AND query NOT LIKE '%system.processes%'";
    let count = context.clickhouse.statement(sql).execute().await.unwrap();
    String::from_utf8_lossy(&count).trim().parse().unwrap()
}

/// The second in which ClickHouse started.
async fn started_at(context: &Context) -> u64 {
    let sql = "SELECT toUnixTimestamp(now()) - uptime()";
    let start = context.clickhouse.statement(sql).execute().await.unwrap();
    String::from_utf8_lossy(&start).trim().parse().unwrap()
}

/// People ask for too much while 500 events come in every second. Prints what others and
/// the events wait. `PER_SECOND` is for other numbers of events.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "slow"]
async fn pressure() {
    let context = Arc::new(common::context().await);
    let mut team = testing::new_team(&context).await;
    team.id = TEAM;
    let engine = Arc::new(common::engine_of(&context, &team));
    let ask = |user: i64, query: String| {
        let engine = engine.clone();
        tokio::spawn(async move {
            let query = json!({"kind": "HogQLQuery", "query": query});
            let start = Instant::now();
            let user = Some(UserId(user));
            let answer = engine
                .run_for(TEAM, user, request(query, Freshness::Recalculate))
                .await;
            (
                start.elapsed().as_millis(),
                answer.map(|_| ()).map_err(|error| error.to_string()),
            )
        })
    };
    // Reads all properties. The number makes each query another one.
    let slow = |n: usize| {
        format!("SELECT max(length(replaceAll(toString(properties), 'a{n}', 'b'))) FROM events")
    };
    // One list of all ids, which cannot go to the disk.
    let large = |n: usize| {
        format!("SELECT length(groupUniqArray(concat(toString(uuid), 'a{n}'))) FROM events")
    };
    // About 600 MB, so each fits alone, but not two of them.
    let parts = (number("EVENTS", 90_000_000) / 30_000_000).max(1) as usize;
    let half = |n: usize| {
        format!(
            "SELECT length(groupUniqArray(cityHash64(uuid, {n}))) FROM events WHERE cityHash64(uuid) % {parts} = {}",
            n % parts
        )
    };
    let kinds: [&dyn Fn(usize) -> String; 3] = [&slow, &large, &half];
    let started = started_at(&context).await;
    let (waits, task) = intake(context.clone(), number("PER_SECOND", 500));
    println!(
        "{:<28}{:>8}{:>8}{:>8}{:>9}{:>9}{:>14}{:>10}",
        "phase", "inserts", "p50 ms", "most ms", "failed", "answers", "others ms", "gone ms"
    );
    let mut most = 0;
    let mut failed = 0;
    // How many people ask, how many queries each has open, and which ones.
    for (name, people, count, kind) in [
        ("nothing else", 0, 0, 0),
        ("one expensive query", 1, 1, 0),
        ("5 expensive queries", 1, 5, 0),
        ("20 expensive queries", 1, 20, 0),
        ("20 over the memory", 1, 20, 1),
        ("20 of 600 MB", 1, 20, 2),
        ("3 people, 7 of 600 MB", 3, 7, 2),
    ] {
        *waits.lock().unwrap() = Default::default();
        let start = Instant::now();
        let numbers = (0..people).flat_map(|who| (0..count).map(move |n| (who, who * count + n)));
        let asked = numbers.map(|(who, n)| ask(10 + who as i64, kinds[kind](n)));
        let asked: Vec<_> = asked.collect();
        // Someone else has small questions all the time.
        let mut others = vec![];
        for n in 0.. {
            if start.elapsed() > Duration::from_secs(20) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            let small = format!(
                "SELECT count() + {n} FROM events WHERE timestamp > now() - toIntervalHour(1)"
            );
            let (ms, answer) = ask(2, small).await.unwrap();
            answer.unwrap();
            others.push(ms);
        }
        // The one with the many queries closes the page.
        let mut answers = std::collections::BTreeMap::<String, usize>::new();
        for one in asked {
            if one.is_finished() {
                let (_, answer) = one.await.unwrap();
                *answers
                    .entry(answer.err().unwrap_or("fine".into()))
                    .or_default() += 1;
            } else {
                one.abort();
            }
        }
        let left = Instant::now();
        while running(&context).await > 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert!(
                left.elapsed() < Duration::from_secs(60),
                "queries go on for nobody"
            );
        }
        let gone = left.elapsed().as_millis();
        let (mut inserts, errors) = std::mem::take(&mut *waits.lock().unwrap());
        inserts.sort_unstable();
        others.sort_unstable();
        let last = inserts.last().copied().unwrap_or_default();
        println!(
            "{name:<28}{:>8}{:>8}{last:>8}{errors:>9}{:>9}{:>14}{gone:>10}",
            inserts.len(),
            inserts.get(inserts.len() / 2).copied().unwrap_or_default(),
            answers.values().sum::<usize>(),
            format!("{}-{}", others[others.len() / 2], others[others.len() - 1]),
        );
        for (answer, count) in answers {
            println!("  {count} x {answer}");
            let is_clear = ["fine", "too much memory", "too long"];
            let is_clear = is_clear.iter().any(|known| answer.contains(known));
            assert!(is_clear, "{answer}");
        }
        // The two numbers in it are not read at the same moment.
        let moved = started_at(&context).await.abs_diff(started);
        assert!(moved < 3, "ClickHouse ended and began again");
        most = most.max(last);
        // Three people have all places, so the next one waits for the end of a query.
        let allowed = if people > 1 { 65_000 } else { 10_000 };
        assert!(others[others.len() / 2] < allowed, "others are held up");
        failed += errors;
    }
    task.abort();
    assert_eq!(failed, 0, "events were not stored");
    assert!(most < 5000, "events had to wait");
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
            // Everyone gets turns of their own.
            let user = Some(UserId(person as i64 + 1));
            let answer = engine.run_for(TEAM, user, request(query, freshness)).await;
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
