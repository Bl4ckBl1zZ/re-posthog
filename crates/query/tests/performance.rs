//! Speed over 5 million events. Not part of the normal run, since it takes a
//! minute and about 1 GB of disk:
//! `cargo nextest run -p app-query --test performance --run-ignored only --no-capture`
#![allow(clippy::unwrap_used)]

mod common;

use std::time::Instant;

use app_core::context::Context;
use app_core::ids::TeamId;
use app_query::execute::{Database, Limits, execute};
use app_query::hogql::{Environment, Options, PropertyOwner, PropertyType, compile, parse_query};
use serde::Deserialize;

/// Kept in the lane's database, so that the next run starts faster.
const TEAM: TeamId = TeamId(900_000);
const EVENTS: u64 = 5_000_000;

const QUERIES: [(&str, &str); 13] = [
    ("count", "SELECT count() FROM events"),
    (
        "events by day, a week",
        "SELECT toStartOfDay(timestamp) AS d, count() FROM events WHERE timestamp >= '2024-02-01' AND timestamp < '2024-02-08' GROUP BY d ORDER BY d",
    ),
    (
        "users by day",
        "SELECT toStartOfDay(timestamp) AS d, uniq(person_id) FROM events GROUP BY d ORDER BY d",
    ),
    (
        "by browser",
        "SELECT properties.$browser AS b, count(), uniq(person_id) FROM events GROUP BY b ORDER BY 2 DESC",
    ),
    (
        "top pages, a month",
        "SELECT properties.$pathname AS p, count() FROM events WHERE event = '$pageview' AND timestamp >= '2024-02-01' AND timestamp < '2024-03-01' GROUP BY p ORDER BY 2 DESC LIMIT 10",
    ),
    (
        "number property",
        "SELECT avg(properties.price) FROM events WHERE event = 'purchase' AND properties.price > 50",
    ),
    (
        "by person property",
        "SELECT person.properties.plan AS p, uniq(person_id) FROM events GROUP BY p",
    ),
    (
        "funnel by person",
        "SELECT l, count() FROM (SELECT person_id, windowFunnel(604800)(toDateTime(timestamp), event = '$pageview', event = 'signed up', event = 'purchase') AS l FROM events WHERE event IN ('$pageview', 'signed up', 'purchase') GROUP BY person_id) GROUP BY l ORDER BY l",
    ),
    (
        "persons who bought",
        "SELECT count() FROM events WHERE person_id IN (SELECT person_id FROM events WHERE event = 'purchase')",
    ),
    (
        "bounce rate, a week",
        "SELECT avg($is_bounce), count() FROM sessions WHERE $start_timestamp >= '2024-02-01' AND $start_timestamp < '2024-02-08'",
    ),
    (
        "by entry page, a week",
        "SELECT session.$entry_pathname AS p, uniq(person_id) FROM events WHERE timestamp >= '2024-02-01' AND timestamp < '2024-02-08' GROUP BY p",
    ),
    (
        "newest events, a day",
        "SELECT uuid, event, properties, timestamp FROM events WHERE timestamp >= '2024-02-07' AND timestamp < '2024-02-08' ORDER BY timestamp DESC LIMIT 100",
    ),
    (
        "newest events, all",
        "SELECT uuid, event, properties, timestamp FROM events ORDER BY timestamp DESC LIMIT 100",
    ),
];

#[derive(Deserialize)]
struct Cost {
    memory: u64,
    bytes: u64,
}

async fn load(context: &Context) {
    let clickhouse = &context.clickhouse;
    let count = clickhouse.statement("SELECT count() FROM events WHERE team_id = {team:Int64}");
    let count = count.param("team", TEAM).execute().await.unwrap();
    if String::from_utf8_lossy(&count)
        .trim()
        .parse::<u64>()
        .unwrap()
        >= EVENTS
    {
        return;
    }
    for from in (0..EVENTS).step_by(500_000) {
        let insert = clickhouse.statement(include_str!("performance.sql"));
        let insert = insert
            .param("team", TEAM)
            .param("from", from)
            .param("count", 500_000);
        insert
            .setting("max_partitions_per_insert_block", 0)
            .execute()
            .await
            .unwrap();
    }
    let persons = "INSERT INTO persons SELECT {team:Int64}, toUUID(concat('00000000-0000-4000-8000-', \
        leftPad(hex(number), 12, '0'))), concat('{\"plan\":\"', ['free','pro','team'][1 + number % 3], '\"}'), \
        true, toDateTime64('2023-12-01 00:00:00', 3, 'UTC'), 1, 0 FROM numbers(200000)";
    clickhouse
        .statement(persons)
        .param("team", TEAM)
        .execute()
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "slow"]
async fn five_million_events() {
    let context = common::context().await;
    load(&context).await;
    let mut env = Environment::new(TEAM);
    env.property_types = [(
        (PropertyOwner::Event, "price".into()),
        PropertyType::Numeric,
    )]
    .into();
    // 1 GB of memory and 4 threads.
    let limits = Limits::default();
    println!(
        "{:<24}{:>8}{:>10}{:>10}{:>7}",
        "query", "ms", "MB read", "MB used", "rows"
    );
    for (name, hogql) in QUERIES {
        let query = parse_query(hogql).unwrap();
        let compiled = compile(&query, &env, &Options::default()).unwrap();
        let since = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S%.6f");
        let mut best = u128::MAX;
        let mut rows = 0;
        for _ in 0..3 {
            let start = Instant::now();
            let result = execute(&Database::of(&context), &compiled, env.timezone, limits).await;
            best = best.min(start.elapsed().as_millis());
            rows = result
                .unwrap_or_else(|error| panic!("{name}: {error}"))
                .rows
                .len();
        }
        context
            .clickhouse
            .statement("SYSTEM FLUSH LOGS query_log")
            .execute()
            .await
            .unwrap();
        let cost = context.clickhouse.statement(
            "SELECT toUInt64(max(memory_usage)) AS memory, toUInt64(max(read_bytes)) AS bytes FROM system.query_log \
             WHERE event_date >= today() - 1 AND type = 'QueryFinish' AND current_database = currentDatabase() \
             AND query LIKE '%FORMAT JSONCompact' AND event_time_microseconds >= {since:DateTime64(6, 'UTC')} SETTINGS output_format_json_quote_64bit_integers = 0",
        );
        let cost = cost.param("since", since);
        let cost = cost.rows::<Cost>().await.unwrap();
        let (read, used) = (cost[0].bytes / 1_000_000, cost[0].memory / 1_000_000);
        println!("{name:<24}{best:>8}{read:>10}{used:>10}{rows:>7}");
        assert!(best < 10_000, "{name} took {best} ms");
    }
}
