//! Speed of web analytics on the 90 million events of `insight_speed.rs`. Run it with
//! `tools/test/insight-speed web` and `web-page`. It writes no events.
#![allow(clippy::unwrap_used)]

mod common;

use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::query::{Freshness, QueryEngine as _, QueryRequest};
use app_core::testing;
use app_query::engine::Engine;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};

const TEAM: TeamId = TeamId(900_001);

/// The queries of the web analytics pages, as `web/src/features/web-analytics` sends them.
/// `true` for what the overview asks for at once.
fn web() -> Vec<(&'static str, bool, Value)> {
    let node = |kind: &str, more: Value| {
        let mut node = json!({"kind": kind, "properties": [], "doPathCleaning": true,
            "filterTestAccounts": false, "compareFilter": {"compare": true}});
        for (name, value) in more.as_object().unwrap() {
            node[name] = value.clone();
        }
        node
    };
    let stats = |by: &str, bounces: bool, time: bool| {
        node(
            "WebStatsTableQuery",
            json!({"breakdownBy": by, "includeBounceRate": bounces,
                "includeAvgTimeOnPage": time, "limit": 10}),
        )
    };
    let filtered = |key: &str, kind: &str, value: &str| {
        node(
            "WebOverviewQuery",
            json!({"properties": [{"key": key, "type": kind, "operator": "exact", "value": [value]}]}),
        )
    };
    let pages = json!([{"kind": "EventsNode", "event": "$pageview"}, {"kind": "EventsNode", "event": "$screen"}]);
    let chart = |math: &str| {
        json!({"kind": "TrendsQuery", "compareFilter": {"compare": true},
            "series": [{"kind": "GroupNode", "operator": "OR", "nodes": pages, "math": math}]})
    };
    let retention = json!({"kind": "RetentionQuery", "retentionFilter":
        {"retentionType": "retention_first_time", "period": "Week", "totalIntervals": 8}});
    let hours = "SELECT toDayOfWeek(timestamp) AS day, toHour(timestamp) AS hour, uniq(person_id) AS people \
        FROM events WHERE event IN ('$pageview', '$screen') AND {filters} GROUP BY day, hour";
    vec![
        ("web overview", true, node("WebOverviewQuery", json!({}))),
        ("web chart visitors", true, chart("dau")),
        ("web pages", true, stats("Page", true, true)),
        (
            "web channels",
            true,
            stats("InitialChannelType", true, false),
        ),
        ("web devices", true, stats("DeviceType", false, false)),
        (
            "web map",
            true,
            node(
                "WebStatsTableQuery",
                json!({"breakdownBy": "Country", "limit": 300}),
            ),
        ),
        ("web goals", true, node("WebGoalsQuery", json!({}))),
        ("web retention", true, retention),
        (
            "web hours",
            true,
            json!({"kind": "HogQLQuery", "query": hours, "filters": {"dateRange": {}}}),
        ),
        ("web chart sessions", false, chart("unique_session")),
        ("web entry pages", false, stats("InitialPage", true, false)),
        ("web exit pages", false, stats("ExitPage", false, false)),
        (
            "web referrers",
            false,
            stats("InitialReferringDomain", true, false),
        ),
        (
            "web utm source",
            false,
            stats("InitialUTMSource", true, false),
        ),
        ("web languages", false, stats("Language", false, false)),
        (
            "web outbound clicks",
            false,
            node("WebExternalClicksTableQuery", json!({"limit": 10})),
        ),
        (
            "web frustration",
            false,
            stats("FrustrationMetrics", false, false),
        ),
        (
            "web overview of country",
            false,
            filtered("$geoip_country_code", "event", "DE"),
        ),
        (
            "web overview of channel",
            false,
            filtered("$channel_type", "session", "Organic Search"),
        ),
        (
            "web overview with goal",
            false,
            node(
                "WebOverviewQuery",
                json!({"conversionGoal": {"customEventName": "purchase"}}),
            ),
        ),
        (
            "web pages with goal",
            false,
            node(
                "WebStatsTableQuery",
                json!({"breakdownBy": "Page", "limit": 10, "conversionGoal": {"customEventName": "purchase"}}),
            ),
        ),
        (
            "web vitals",
            false,
            node(
                "WebVitalsPathBreakdownQuery",
                json!({"metric": "LCP", "percentile": "p75", "thresholds": [2500, 4000]}),
            ),
        ),
        (
            "web attribution",
            false,
            json!({"kind": "SessionAttributionExplorerQuery", "groupBy": ["ChannelType"], "limit": 200,
                "filters": {"dateRange": {}, "properties": []}}),
        ),
    ]
}

/// Puts the dates and the interval into the query.
fn request(mut query: Value, days: i64) -> QueryRequest {
    let range = json!({"date_from": format!("-{days}d")});
    match query["kind"].as_str() {
        Some("HogQLQuery" | "SessionAttributionExplorerQuery") => {
            query["filters"]["dateRange"] = range;
        }
        _ => query["dateRange"] = range,
    }
    if query["kind"] == "TrendsQuery" {
        query["interval"] = if days > 100 { "week" } else { "day" }.into();
    }
    QueryRequest {
        query,
        filters_override: None,
        variables_override: None,
        freshness: Freshness::Recalculate,
    }
}

/// `RANGES=7,30`
fn ranges() -> Vec<i64> {
    let ranges = std::env::var("RANGES").unwrap_or_else(|_| "7,30,180".to_owned());
    ranges
        .split(',')
        .map(|days| days.parse().unwrap())
        .collect()
}

/// `MINUTES`: nothing new begins after that. A query takes a minute at most.
fn budget() -> Duration {
    let minutes = std::env::var("MINUTES").ok();
    Duration::from_secs(60 * minutes.map_or(1000, |minutes| minutes.parse().unwrap()))
}

/// The engine for the team with the events, which gets two actions.
async fn filled() -> (Context, Engine) {
    let context = common::context().await;
    let count = "SELECT count() FROM events WHERE team_id = {team:Int64}";
    let count = context.clickhouse.statement(count).param("team", TEAM);
    let count = String::from_utf8(count.execute().await.unwrap().to_vec()).unwrap();
    assert!(
        count.trim().len() > 6,
        "there are only {} events: fill it first",
        count.trim()
    );
    let mut team = testing::new_team(&context).await;
    let actions = "INSERT INTO actions (project_id, name, steps) VALUES \
        ($1, 'Bought', '[{\"event\": \"purchase\"}]'), ($1, 'Signed up', '[{\"event\": \"signed up\"}]')";
    let insert = sqlx::query(actions).bind(team.project_id);
    insert.execute(&context.postgres).await.unwrap();
    team.id = TEAM;
    let engine = common::engine_of(&context, &team);
    (context, engine)
}

#[derive(Default, Deserialize)]
struct Cost {
    memory: u64,
    bytes: u64,
    rows: u64,
}

#[tokio::test]
#[ignore = "slow"]
async fn measure() {
    let (context, engine) = filled().await;
    let only = std::env::var("ONLY").unwrap_or_default();
    let (begin, budget) = (Instant::now(), budget());
    println!(
        "{:<28}{:>5}{:>8}{:>9}{:>9}{:>9}",
        "insight", "days", "ms", "MB used", "GB read", "M rows"
    );
    for days in ranges() {
        for (name, _, query) in web() {
            if !name.contains(&only) {
                continue;
            }
            if begin.elapsed() > budget {
                println!("{name:<28}{days:>5}  not measured, the time is up");
                continue;
            }
            let since = Utc::now().format("%Y-%m-%d %H:%M:%S%.6f").to_string();
            let start = Instant::now();
            let result = engine.run(TEAM, request(query, days)).await;
            let ms = start.elapsed().as_millis();
            // ClickHouse writes the log only after it has given back the memory.
            let mut cost = Cost::default();
            for _ in 0..20 {
                let flush = context.clickhouse.statement("SYSTEM FLUSH LOGS query_log");
                flush.execute().await.unwrap();
                let cost_of = context.clickhouse.statement(
                    "SELECT toUInt64(max(memory_usage)) AS memory, toUInt64(sum(read_bytes)) AS bytes, toUInt64(sum(read_rows)) AS rows \
                     FROM system.query_log WHERE event_date >= today() - 1 AND type != 'QueryStart' \
                     AND (query LIKE '%FORMAT JSONCompact' OR length(query) >= 100000) AND event_time_microseconds >= {since:DateTime64(6, 'UTC')} \
                     SETTINGS output_format_json_quote_64bit_integers = 0",
                );
                let found = cost_of.param("since", &since).rows::<Cost>().await.unwrap();
                cost = found.into_iter().next().unwrap();
                if cost.memory > 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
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

/// The overview of web analytics, whose queries come at once and take turns.
#[tokio::test]
#[ignore = "slow"]
async fn web_page() {
    let (_, engine) = filled().await;
    let (begin, budget) = (Instant::now(), budget());
    for days in ranges() {
        if begin.elapsed() > budget {
            println!("page of {days} days: not measured, the time is up");
            continue;
        }
        let start = Instant::now();
        let queries = web().into_iter().filter(|(_, at_once, _)| *at_once);
        let queries = queries.map(|(name, _, query)| {
            let engine = &engine;
            async move {
                let result = engine.run(TEAM, request(query, days)).await;
                let note = if result.is_ok() { "" } else { " FAILED" };
                (start.elapsed().as_millis(), format!("{name}{note}"))
            }
        });
        let mut done = futures::future::join_all(queries).await;
        done.sort();
        let list: Vec<_> = done
            .iter()
            .map(|(ms, name)| format!("{name} {ms}"))
            .collect();
        println!(
            "page of {days} days, ms until each is there: {}",
            list.join(", ")
        );
    }
}
