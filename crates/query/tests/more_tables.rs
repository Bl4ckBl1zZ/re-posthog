//! Tables and columns of PostHog's SQL beside those of events: logs, traces, and where a
//! person came from first.
#![allow(clippy::unwrap_used)]

mod common;

use app_core::testing;
use app_query::hogql::Environment;
use common::{context, event, insert, person, rows, with};
use serde_json::{Value, json};

#[tokio::test]
async fn logs_and_spans() {
    let context = context().await;
    let (team, other) = (
        testing::new_team(&context).await,
        testing::new_team(&context).await,
    );
    let line = |team: i64, body: &str, expires: &str| {
        json!({"team_id": team, "uuid": person(1), "timestamp": "2026-12-01 10:00:00.250000",
            "observed_timestamp": "2026-12-01 10:00:01", "trace_id": "AB", "span_id": "CD",
            "body": body, "severity_text": "error", "severity_number": 17,
            "service_name": "shop", "attributes": {"http.route": "/pay"},
            "resource_attributes": {"host": "a1"}, "expires_at": expires})
    };
    let lines = [
        line(team.id.0, "it broke", "2099-01-01 00:00:00"),
        line(team.id.0, "too old", "2020-01-01 00:00:00"),
        line(other.id.0, "foreign", "2099-01-01 00:00:00"),
    ];
    insert(&context.clickhouse, "logs", &lines).await;
    let span = |team: i64, name: &str| {
        json!({"team_id": team, "uuid": person(2), "trace_id": "AB", "span_id": "CD",
            "is_root_span": true, "name": name, "timestamp": "2026-12-01 10:00:00",
            "end_time": "2026-12-01 10:00:02", "duration_nano": 2_000_000_000_u64,
            "observed_timestamp": "2026-12-01 10:00:03", "service_name": "shop",
            "attributes": {"db": "main"}, "status_code": 2, "events": "[{\"name\": \"retry\"}]",
            "links": "[]", "expires_at": "2099-01-01 00:00:00"})
    };
    let spans = [span(team.id.0, "pay"), span(other.id.0, "foreign")];
    insert(&context.clickhouse, "trace_spans", &spans).await;

    let env = Environment::new(team.id);
    let line = "SELECT body, message, level, severity_number, attributes.http.route, \
                attributes['http.route'], attributes.nothing, resource_attributes.host FROM logs \
                WHERE timestamp > '2026-12-01' AND service_name = 'shop'";
    let line = line.replace("attributes.http.route", "attributes.`http.route`");
    for (hogql, expected) in [
        (
            line.as_str(),
            r#"[["it broke","it broke","error",17,"/pay","/pay",null,"a1"]]"#,
        ),
        // The saved insight that PostHog makes for its traces.
        (
            "SELECT timestamp, service_name, name, duration_nano / 1000000 AS duration_ms, \
             status_code, trace_id, span_id FROM posthog.trace_spans \
             WHERE timestamp > toDateTime('2026-11-30') ORDER BY timestamp DESC LIMIT 100",
            r#"[["2026-12-01T10:00:00Z","shop","pay",2000,2,"AB","CD"]]"#,
        ),
        (
            "SELECT s.name, l.body, JSONExtractString(s.events[1], 'name'), \
             toDate(s.time_bucket) FROM trace_spans s \
             JOIN posthog.logs l ON l.trace_id = s.trace_id AND l.span_id = s.span_id",
            r#"[["pay","it broke","retry","2026-12-01"]]"#,
        ),
        ("SELECT count() FROM logs", "[[1]]"),
    ] {
        assert_eq!(rows(&context, &env, hogql).await, expected, "{hogql}");
    }
    let all = rows(&context, &env, "SELECT * FROM logs").await;
    let all: Value = serde_json::from_str(&all).unwrap();
    let attributes = json!({"http.route": "/pay"});
    let row = all[0].as_array().unwrap();
    assert!(row.contains(&attributes), "{all}");
}

/// With a dot and in brackets: what a row does not have is NULL, and not an empty text.
#[tokio::test]
async fn missing_keys_are_null() {
    let context = context().await;
    let team = testing::new_team(&context).await;
    let own = json!({"it.is": "x", "none": ""});
    let common = json!({"team_id": team.id.0, "uuid": person(1), "service_name": "shop",
        "timestamp": "2026-12-01 10:00:00", "observed_timestamp": "2026-12-01 10:00:00",
        "attributes": own, "resource_attributes": own, "expires_at": "2099-01-01 00:00:00"});
    let line = with(common.clone(), json!({"body": "nothing"}));
    insert(&context.clickhouse, "logs", &[line]).await;
    let span = with(
        common,
        json!({"name": "nothing", "events": "[]", "links": "[]"}),
    );
    insert(&context.clickhouse, "trace_spans", &[span]).await;
    let row = event(team.id, "a", "d", "2026-12-01 10:00:00", own.clone());
    insert(&context.clickhouse, "events", &[row]).await;

    let env = Environment::new(team.id);
    let places = [
        ("logs", "attributes"),
        ("logs", "resource_attributes"),
        ("trace_spans", "attributes"),
        ("trace_spans", "resource_attributes"),
        ("events", "properties"),
    ];
    // For each key the value, and which conditions find the row.
    let conditions = [
        "= ''",
        "!= ''",
        "IS NULL",
        "IS NOT NULL",
        "IN ('')",
        "NOT IN ('')",
        "LIKE '%'",
        "= 'x'",
        "IN ('x', 'y')",
        "IN ('x', '')",
    ];
    let keys = [
        ("it.is", json!("x"), [0, 1, 0, 1, 0, 1, 1, 1, 1, 1]),
        ("none", json!(""), [1, 0, 0, 1, 1, 0, 1, 0, 0, 1]),
        ("nobody has it", Value::Null, [0, 1, 1, 0, 0, 1, 0, 0, 0, 0]),
    ];
    for (table, column) in places {
        for (key, value, found) in &keys {
            for name in [
                format!("{column}.`{key}`"),
                format!("{column}['{key}']"),
                format!("l.{column}.`{key}`"),
                format!("l.{column}['{key}']"),
            ] {
                let there = i32::from(!value.is_null());
                let hogql =
                    format!("SELECT any({name}), count({name}), uniq({name}) FROM {table} l");
                let expected = json!([[value, there, there]]).to_string();
                assert_eq!(rows(&context, &env, &hogql).await, expected, "{hogql}");
                let hogql = format!("SELECT {name} FROM {table} l");
                let expected = json!([[value]]).to_string();
                assert_eq!(rows(&context, &env, &hogql).await, expected, "{hogql}");
                for (condition, found) in conditions.iter().zip(found) {
                    let hogql = format!("SELECT count() FROM {table} l WHERE {name} {condition}");
                    let expected = json!([[found]]).to_string();
                    assert_eq!(rows(&context, &env, &hogql).await, expected, "{hogql}");
                }
            }
        }
    }
    // As in PostHog, only the column of the table itself knows what is missing.
    for (hogql, expected) in [
        ("SELECT attributes[body] FROM logs", r#"[[""]]"#),
        (
            "SELECT a['nothing'], a['it.is'] FROM (SELECT attributes AS a FROM logs)",
            r#"[["","x"]]"#,
        ),
        (
            "SELECT l.attributes['nothing'], s.attributes['it.is'] FROM logs l \
             JOIN trace_spans s ON l.trace_id = s.trace_id",
            r#"[[null,"x"]]"#,
        ),
    ] {
        assert_eq!(rows(&context, &env, hogql).await, expected, "{hogql}");
    }
}

/// By the first visit of the person and not by that of the session.
#[tokio::test]
async fn where_a_person_came_from() {
    let context = context().await;
    let team = testing::new_team(&context).await;
    let visits = [
        json!({"$initial_referring_domain": "www.google.com"}),
        json!({"$initial_referring_domain": "$direct"}),
        json!({"$initial_referring_domain": "www.google.com", "$initial_gclid": "x"}),
        json!({"$initial_utm_source": "newsletter", "$initial_utm_medium": "email"}),
        json!({}),
    ];
    let expected = json!([
        ["Organic Search", "Organic Search"],
        ["Direct", "$direct"],
        ["Paid Search", "Organic Search"],
        ["Email", null],
        ["Unknown", null],
    ]);
    let (mut persons, mut events) = (vec![], vec![]);
    for (index, properties) in visits.iter().enumerate() {
        let id = person(index as u128 + 1);
        let time = format!("2026-12-01 10:00:0{index}");
        persons.push(json!({"team_id": team.id.0, "id": id, "created_at": time,
            "properties": properties.to_string(), "is_identified": true, "is_deleted": false,
            "version": 1}));
        let row = event(team.id, "$pageview", &format!("d{index}"), &time, json!({}));
        let own = json!({"person_id": id, "person_properties": properties.to_string()});
        events.push(with(row, own));
    }
    insert(&context.clickhouse, "persons", &persons).await;
    insert(&context.clickhouse, "events", &events).await;
    let (channel, domain) = (
        "$virt_initial_channel_type",
        "$virt_initial_referring_domain_type",
    );
    for current in [true, false] {
        let mut env = Environment::new(team.id);
        env.person_properties_current = current;
        for hogql in [
            format!("SELECT {channel}, {domain} FROM persons ORDER BY created_at"),
            format!(
                "SELECT properties.{channel}, properties.{domain} FROM persons ORDER BY created_at"
            ),
            format!("SELECT person.{channel}, person.{domain} FROM events ORDER BY timestamp"),
            // As PostHog saves the filter of a person.
            format!(
                "SELECT person.properties.{channel}, person.properties.{domain} FROM events \
                 ORDER BY timestamp"
            ),
        ] {
            let found = rows(&context, &env, &hogql).await;
            assert_eq!(found, expected.to_string(), "{hogql}, current: {current}");
        }
        let hogql = format!("SELECT count() FROM events WHERE person.{channel} = 'Organic Search'");
        assert_eq!(rows(&context, &env, &hogql).await, "[[1]]");
    }
}
