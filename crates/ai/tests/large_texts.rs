//! What the AI pages and SQL need for a day with very large prompts. Prints a table:
//! `cargo nextest run -p app-ai --test large_texts --run-ignored only --no-capture`
//! With `LARGE_EVENTS`, normally 100, of 24 MB each in 20 traces, among many small ones. What
//! needs no texts must work.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use app_core::testing;
use app_query::engine::Engine;
use app_query::execute::Database;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt as _;
use serde::Deserialize;
use serde_json::{Value, json};
use tower::ServiceExt as _;

#[derive(Deserialize)]
struct Needed {
    code: i32,
    mb: u64,
    ms: u64,
    sql: String,
}

#[tokio::test]
#[ignore = "takes minutes, and measures"]
async fn a_day_with_large_prompts() {
    let context = testing::context();
    testing::seed(&context).await;
    let team = testing::new_team(&context).await;
    let id = team.id.0;
    let mut context = testing::context_with(vec![team]);
    let engine = Engine::new(
        context.postgres.clone(),
        Database::of(&context),
        context.teams.clone(),
        context.persons.clone(),
        64 << 20,
    );
    context.query = Arc::new(engine);
    let count = std::env::var("LARGE_EVENTS").map_or(100, |count| count.parse::<u32>().unwrap());
    for n in 0..count {
        let sql = format!(
            "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, \
             properties, version) SELECT {id}, generateUUIDv4(), '$ai_generation', \
             'user-{person}', now64(6) - INTERVAL {n} SECOND, now64(6), \
             '{{\"$ai_trace_id\":\"t{trace}\",\"$ai_session_id\":\"s1\",\"$ai_model\":\"m\",\
             \"$ai_provider\":\"p\",\"$ai_total_cost_usd\":0.25,\"$ai_input_tokens\":10,\
             \"$ai_output_tokens\":5,\"$ai_latency\":1.5,\"$ai_is_error\":{error},\
             \"$ai_error\":\"no\",\"$ai_input\":[{{\"role\":\"user\",\"content\":\"' || \
             repeat(repeat(hex(sipHash128({n})), 31), 24000) || '\"}}],\"plan\":\"free\"}}', 1",
            person = n % 5,
            trace = n % 20,
            error = n % 10 == 0,
        );
        let insert = context.clickhouse.statement(sql);
        insert.execute().await.unwrap();
    }
    // `FINAL` reads rows of parts that overlap together, so the small ones are all around.
    for part in 0..5 {
        let sql = format!(
            "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, \
             properties, version) SELECT {id}, generateUUIDv4(), '$ai_generation', \
             'user-' || (number % 5), now64(6) - INTERVAL (number % {count}) SECOND, now64(6), \
             '{{\"$ai_trace_id\":\"small-' || (number % 3000) || '\",\"$ai_model\":\"m\",\
             \"$ai_total_cost_usd\":0.01,\"$ai_span_name\":\"part {part}\"}}', 1 FROM numbers(4000)"
        );
        let insert = context.clickhouse.statement(sql);
        insert.execute().await.unwrap();
    }
    let sql = format!(
        "SELECT toString(max(uuid)) AS sql, 0 AS code, 0 AS mb, 0 AS ms FROM events \
        WHERE team_id = {id} AND length(properties) > 1000000"
    );

    let found = context
        .clickhouse
        .statement(sql.to_owned())
        .rows::<Needed>()
        .await;
    let large = format!("events/{}/", found.unwrap()[0].sql);
    let ai = app_ai::routes().split_for_parts().0;
    let router = ai
        .merge(app_query::routes().split_for_parts().0)
        .with_state(context.clone());
    let send = async |method: &str, path: String, body: Value| {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("authorization", format!("Test {id}"));
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let request = request.body(Body::from(body)).unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, body)
    };
    let page = |path: &str| ("GET", format!("/api/projects/{id}/ai/{path}"), Value::Null);
    let sql = |query: &str| {
        let body = json!({"query": {"kind": "HogQLQuery", "query": query}});
        ("POST", format!("/api/environments/{id}/query/"), body)
    };
    let traces = json!({"query": {"kind": "TracesQuery", "dateRange": {"date_from": "-7d"}}});
    let one = json!({"query": {"kind": "TraceQuery", "traceId": "t1",
        "dateRange": {"date_from": "-7d"}}});
    let query = format!("/api/environments/{id}/query/");
    let mut wrong = vec![];
    for (method, path, body) in [
        page("overview/"),
        page("traces/"),
        page("traces/t1/"),
        page("events/"),
        page("events/?limit=10&errors=true"),
        page("sessions/"),
        page(&large),
        ("POST", query.clone(), traces),
        ("POST", query, one),
        sql("SELECT count(), sum(toFloat(properties.$ai_total_cost_usd)) FROM events"),
        sql(
            "SELECT properties.$ai_model, count(), sum(toFloat(properties.$ai_input_tokens)) \
             FROM events WHERE event = '$ai_generation' GROUP BY 1",
        ),
        sql("SELECT properties.plan, count() FROM events GROUP BY 1"),
        sql("SELECT event, timestamp, distinct_id FROM events ORDER BY timestamp DESC LIMIT 100"),
        sql("SELECT length(properties.$ai_input) FROM events LIMIT 100"),
        sql("SELECT properties.$ai_input FROM events ORDER BY timestamp DESC LIMIT 1"),
        sql("SELECT * FROM events ORDER BY timestamp DESC LIMIT 10"),
        sql("SELECT count() FROM events WHERE properties.$ai_input ILIKE '%zebra%'"),
        sql("SELECT count() FROM events WHERE properties ILIKE '%zebra%'"),
    ] {
        let mark = "SELECT toString(now64(6)) AS sql, 0 AS code, 0 AS mb, 0 AS ms";
        let read = async |sql: &str| -> Vec<Needed> {
            let read = context.clickhouse.statement(sql.to_owned());
            read.setting("output_format_json_quote_64bit_integers", 0)
                .rows()
                .await
                .unwrap()
        };
        let began = read(mark).await.remove(0).sql;
        let (status, answer) = send(method, path.clone(), body.clone()).await;
        let flush = context.clickhouse.statement("SYSTEM FLUSH LOGS query_log");
        flush.execute().await.unwrap();
        let sql = format!(
            "SELECT toInt32(max(exception_code)) AS code, \
             toUInt64(max(memory_usage) / 1000000) AS mb, max(query_duration_ms) AS ms, \
             toString(count()) AS sql FROM system.query_log WHERE type != 'QueryStart' \
             AND current_database = currentDatabase() AND query_kind = 'Select' \
             AND event_time_microseconds >= '{began}' AND query NOT LIKE '%now64(6)) AS sql%'"
        );
        let needed = read(&sql).await.remove(0);
        let what = body["query"]["query"].as_str().unwrap_or_else(|| {
            let kind = body["query"]["kind"].as_str();
            kind.unwrap_or(path.rsplit("/ai/").next().unwrap())
        });
        let text = String::from_utf8_lossy(&answer[..answer.len().min(160)]).into_owned();
        println!(
            "LARGE {status} | {} MB | {} ms | ClickHouse {} | {} queries | {what} | {} bytes {}",
            needed.mb,
            needed.ms,
            needed.code,
            needed.sql,
            answer.len(),
            if status == 200 { "" } else { &text }
        );
        let is_page = !path.ends_with("/query/") || what.starts_with("Trace");
        // The one event is shown with its text. The other two first try it with the texts.
        let has_texts = path.contains(&large) || what.starts_with("Trace");
        if is_page && (status != 200 || needed.mb > 300 && !has_texts) {
            wrong.push(format!("{what}: {status}, {} MB", needed.mb));
        }
        if what == "TraceQuery" {
            let answer: Value = serde_json::from_slice(&answer).unwrap();
            let all = &answer["results"][0]["events"][0]["properties"];
            let expected = json!({"$ai_trace_id": "t1", "$ai_session_id": "s1", "$ai_model": "m",
                "$ai_provider": "p", "$ai_total_cost_usd": 0.25, "$ai_input_tokens": 10,
                "$ai_output_tokens": 5, "$ai_latency": 1.5, "$ai_is_error": false,
                "$ai_error": "no", "plan": "free", "$ai_texts_left_out": true});
            assert_eq!(all, &expected);
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
