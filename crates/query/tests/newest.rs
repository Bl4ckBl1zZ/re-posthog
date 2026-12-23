//! The newest events are found without reading all, and are the same as if all were read.
#![allow(clippy::unwrap_used)]

mod common;
#[allow(dead_code)]
#[path = "common/random.rs"]
mod random;

use app_core::clickhouse::ClickHouse;
use app_core::ids::TeamId;
use app_core::query::{Freshness, QueryEngine as _, QueryRequest, QueryResponse};
use app_query::engine::Engine;
use chrono::{DateTime, Duration, Utc};
use common::{event, insert, person, with};
use random::Random;
use serde_json::{Value, json};
use uuid::Uuid;

fn text(time: DateTime<Utc>) -> String {
    time.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
}

/// Events of 100 days and some of tomorrow. Many have the same time, some are stored twice,
/// and some persons were merged.
async fn fill(clickhouse: &ClickHouse, team: TeamId, begin: DateTime<Utc>) {
    let mut random = Random(7);
    let mut rows = Vec::new();
    for number in 0..700_u32 {
        let days = match number % 4 {
            0 => 0,
            1 => random.below(7),
            _ => random.below(100),
        };
        let second = random.below(200) * 400;
        let time = begin - Duration::days(days as i64) - Duration::seconds(second as i64);
        let time = if number % 100 == 0 {
            begin + Duration::hours(20)
        } else {
            time
        };
        let user = random.below(12);
        let name = ["$pageview", "purchase", "rare"][if number % 90 == 0 {
            2
        } else {
            number as usize % 2
        }];
        let plan = ["free", "pro"][random.below(2)];
        let properties = json!({"plan": plan, "price": number, "$browser": "Chrome"});
        let row = with(
            event(team, name, &format!("u{user}"), &text(time), properties),
            json!({"uuid": Uuid::from_u128(0x7000_0000_0000_4000_8000_0000_0000_0000 + u128::from(number)),
                "person_id": person(user as u128), "elements_chain": format!("chain {number}"),
                "person_properties": json!({"email": format!("{user}@example.com")}).to_string()}),
        );
        if number % 5 == 0 {
            rows.push(with(
                row.clone(),
                json!({"version": 2, "elements_chain": format!("again {number}")}),
            ));
        }
        rows.push(row);
    }
    // In parts of their own, so that ClickHouse has to put the versions together.
    for part in rows.chunks(150) {
        insert(clickhouse, "events", part).await;
    }
    let merged = [3, 7].map(|user| {
        json!({"team_id": team.0, "distinct_id": format!("u{user}"), "person_id": person(1), "version": 1, "is_deleted": 0})
    });
    insert(clickhouse, "person_overrides", &merged).await;
    let persons: Vec<Value> = (0..12)
        .map(|user| {
            json!({"team_id": team.0, "id": person(user), "properties": json!({"email": format!("now-{user}@example.com")}).to_string(),
                "is_identified": true, "created_at": "2024-01-01 00:00:00", "version": 1, "is_deleted": 0})
        })
        .collect();
    insert(clickhouse, "persons", &persons).await;
}

async fn ask(engine: &Engine, team: TeamId, query: &str) -> QueryResponse {
    let request = QueryRequest {
        query: json!({"kind": "HogQLQuery", "query": query}),
        filters_override: None,
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    match engine.run(team, request).await {
        Ok(answer) => answer,
        Err(error) => panic!("{query}: {error:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_newest_events_are_those_of_the_whole_table() {
    let context = common::context().await;
    for current in [true, false] {
        let change = |team: &mut app_core::teams::Team| team.person_properties_current = current;
        let (engine, target) = common::insight_engine(&context, change).await;
        let team = target.team.id;
        fill(&context.clickhouse, team, Utc::now()).await;
        let columns = [
            "*",
            "event, properties",
            "uuid, person_id, person.properties.email",
            "timestamp AS at, elements_chain",
            "properties.plan AS plan, upper(plan) AS big, properties.price",
            "e.distinct_id, toDate(timestamp) AS day",
        ];
        let filters = [
            "",
            "event = 'purchase'",
            "event = 'rare'",
            "properties.plan = 'pro' AND event != 'rare'",
            "properties.price > 650",
            "person.properties.email LIKE '%1@example.com'",
            "person_id = '{person}'",
            "timestamp < now() - INTERVAL 57777 MINUTE",
            "timestamp >= now() - INTERVAL 4321 MINUTE AND event = '$pageview'",
            "event = 'never'",
            "properties.price < 0 OR distinct_id IN ('u1', 'u3')",
        ];
        let orders = [
            "timestamp DESC, uuid",
            "e.timestamp DESC, event DESC, uuid DESC",
        ];
        let limits = [
            "",
            "LIMIT 1",
            "LIMIT 7 OFFSET 3",
            "LIMIT 100 OFFSET 40",
            "LIMIT 650",
            "LIMIT 5000",
            "LIMIT 20 OFFSET 900",
        ];
        let mut random = Random(if current { 11 } else { 12 });
        let mut pick = |from: &[&str]| from[random.below(from.len())].to_owned();
        for number in 0..60 {
            // Each filter at least a few times.
            let filter =
                filters[number % filters.len()].replace("{person}", &person(1).to_string());
            let filter = if filter.is_empty() {
                filter
            } else {
                format!("WHERE {filter}")
            };
            let query = format!(
                "SELECT {} FROM events AS e {filter} ORDER BY {} {}",
                pick(&columns),
                pick(&orders),
                pick(&limits)
            );
            let found = ask(&engine, team, &query).await;
            // The same without the search.
            let whole = common::run(&context, &target.environment, &query)
                .await
                .unwrap();
            let rows: Vec<Value> = whole.rows.into_iter().map(Value::Array).collect();
            assert_eq!(found.results, Value::Array(rows), "{query}");
            assert_eq!(found.has_more, whole.has_more, "{query}");
            assert_eq!(
                (found.columns, found.types),
                (Some(whole.columns), Some(whole.types)),
                "{query}"
            );
        }
        // Without `uuid` any of the events with the same time may be the last.
        for limit in [1, 10, 300] {
            let query =
                format!("SELECT timestamp FROM events ORDER BY timestamp DESC LIMIT {limit}");
            let whole = common::run(&context, &target.environment, &query)
                .await
                .unwrap();
            let rows: Vec<Value> = whole.rows.into_iter().map(Value::Array).collect();
            assert_eq!(
                ask(&engine, team, &query).await.results,
                Value::Array(rows),
                "{query}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn other_projects_and_faults_stay_what_they_are() {
    let context = common::context().await;
    let (engine, target) = common::insight_engine(&context, |_| {}).await;
    let (_, other) = common::insight_engine(&context, |_| {}).await;
    fill(&context.clickhouse, other.team.id, Utc::now()).await;
    let query = "SELECT * FROM events ORDER BY timestamp DESC LIMIT 10";
    assert!(ask(&engine, target.team.id, query).await.results == json!([]));
    let id = Uuid::from_u128(0x7000_0000_0000_4000_8000_0000_0000_0001);
    let query =
        format!("SELECT * FROM events WHERE uuid = '{id}' ORDER BY timestamp DESC LIMIT 10");
    assert!(ask(&engine, target.team.id, &query).await.results == json!([]));
    // The message is about the query as it was written.
    let request = |query: &str| QueryRequest {
        query: json!({"kind": "HogQLQuery", "query": query}),
        filters_override: None,
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    let wrong =
        "SELECT event FROM events WHERE nothing_like_this = 1 ORDER BY timestamp DESC LIMIT 10";
    let error = engine
        .run(target.team.id, request(wrong))
        .await
        .unwrap_err();
    assert!(
        format!("{error:?}").contains("nothing_like_this"),
        "{error:?}"
    );
}
