//! Tests against the lane's databases, with fakes for the other modules.
#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::io::Write as _;
use std::pin::pin;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use app_capture::disk_log::{self, DiskLog};
use app_core::context::Context;
use app_core::log::Stream;
use app_core::teams::Team;
use app_core::testing::{self, FakeAuth, FakeTeams, MemoryLog};
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use chrono::Utc;
use http_body_util::BodyExt as _;
use prost::Message as _;
use serde_json::{Value, json};
use tower::ServiceExt as _;

use crate::consumer::{self, CONSUMER, STREAM, Settings};
use crate::otlp::{
    Any, AnyValue, KeyValue, LogRecord, LogsRequest, Resource, ResourceLogs, ScopeLogs,
};

const FAST: Settings = Settings {
    read_bytes: 1 << 20,
    batch_bytes: 1 << 20,
    wait: Duration::ZERO,
    max_pause: Duration::from_millis(20),
};

struct Setup {
    context: Context,
    team: Team,
    other: Team,
}

async fn setup() -> Setup {
    let mut context = testing::context();
    testing::seed(&context).await;
    let team = testing::new_team(&context).await;
    let other = testing::new_team(&context).await;
    let teams = FakeTeams(vec![Arc::new(team.clone()), Arc::new(other.clone())]);
    context.auth = Arc::new(FakeAuth(teams.clone()));
    context.teams = Arc::new(teams);
    context.log = Arc::new(MemoryLog::default());
    Setup {
        context,
        team,
        other,
    }
}

async fn request(context: &Context, request: Request<Body>) -> (StatusCode, Value) {
    let router = crate::routes().split_for_parts().0;
    let router = router.with_state(context.clone());
    let answer = router.oneshot(request).await.unwrap();
    let status = answer.status();
    let body = answer.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

async fn send(context: &Context, path: &str, token: &str, body: impl Into<Body>) -> StatusCode {
    let builder = Request::post(path).header(header::AUTHORIZATION, format!("Bearer {token}"));
    request(context, builder.body(body.into()).unwrap()).await.0
}

async fn stored_up_to(context: &Context, end: u64) {
    loop {
        let position = context.log.position(STREAM, CONSUMER).await;
        if position.is_ok_and(|position| position.committed >= end) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

async fn drain(context: &Context) {
    let end = context.log.bounds(STREAM).await.unwrap().end;
    let limited = tokio::time::timeout(Duration::from_secs(60), async {
        tokio::select! {
            () = stored_up_to(context, end) => {}
            () = consumer::run(context, FAST) => {}
        }
    });
    limited.await.expect("the consumer does not get on");
}

impl Setup {
    async fn call(&self, auth: &str, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let uri = format!("/api/projects/{}/{path}", self.team.id);
        let builder = Request::builder().method(method).uri(uri);
        let builder = builder.header(header::CONTENT_TYPE, "application/json");
        let builder = builder.header(header::AUTHORIZATION, auth);
        request(
            &self.context,
            builder.body(body.to_string().into()).unwrap(),
        )
        .await
    }

    async fn ok(&self, method: &str, path: &str, body: Value) -> Value {
        let auth = format!("Test {}", self.team.id);
        let (status, answer) = self.call(&auth, method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
        answer
    }

    /// Bodies of the logs that a query finds, the latest first.
    async fn found(&self, query: Value) -> Vec<String> {
        let answer = self
            .ok("POST", "logs/query/", json!({"query": query}))
            .await;
        let logs = answer["results"].as_array().unwrap().iter();
        logs.map(|log| log["body"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn store(&self, path: &str, body: Value) {
        let status = send(&self.context, path, &self.team.api_token, body.to_string()).await;
        assert_eq!(status, StatusCode::OK);
        drain(&self.context).await;
    }
}

fn nanos(seconds_ago: i64) -> String {
    ((Utc::now().timestamp_micros() - seconds_ago * 1_000_000) * 1000).to_string()
}

fn log(seconds_ago: i64, level: &str, body: &str, attributes: Value) -> Value {
    json!({"timeUnixNano": nanos(seconds_ago), "severityText": level,
        "body": {"stringValue": body}, "attributes": fields(&attributes)})
}

fn fields(values: &Value) -> Value {
    let fields = values.as_object().unwrap().iter().map(|(key, value)| {
        let value = match value {
            Value::String(_) => json!({"stringValue": value}),
            Value::Bool(_) => json!({"boolValue": value}),
            _ => json!({"intValue": value.to_string()}),
        };
        json!({"key": key, "value": value})
    });
    fields.collect()
}

fn logs(service: &str, logs: Vec<Value>) -> Value {
    json!({"resourceLogs": [{
        "resource": {"attributes": fields(&json!({"service.name": service, "host": "a1"}))},
        "scopeLogs": [{"scope": {"name": "app", "version": "2"}, "logRecords": logs}],
    }]})
}

fn filter(kind: &str, key: &str, operator: &str, value: Value) -> Value {
    json!({"filterGroup": [{"key": key, "type": kind, "operator": operator, "value": value}]})
}

#[tokio::test]
async fn logs_are_found_with_every_filter() {
    let s = setup().await;
    let trace = "0af7651916cd43dd8448eb211c80319c";
    let mut first = log(
        30,
        "ERROR",
        "Payment 100% failed",
        json!({"status": 500, "user": "ann"}),
    );
    first["traceId"] = trace.into();
    first["spanId"] = "b7ad6b7169203331".into();
    let sent = logs(
        "shop",
        vec![
            first,
            log(
                20,
                "warn",
                "slow answer",
                json!({"status": 200, "sessionId": "session-1"}),
            ),
            log(
                10,
                "",
                r#"{"level":"debug","msg":"cache"}"#,
                json!({"ok": true}),
            ),
        ],
    );
    s.store("/i/v1/logs", sent).await;
    s.store(
        "/v1/logs/",
        logs("mail", vec![log(5, "info", "sent", json!({"user": "bob"}))]),
    )
    .await;

    let failed = "Payment 100% failed";
    let cache = r#"{"level":"debug","msg":"cache"}"#;
    let all = vec!["sent", cache, "slow answer", failed];
    assert_eq!(s.found(json!({})).await, all);
    let mut reversed = all.clone();
    reversed.reverse();
    assert_eq!(s.found(json!({"orderBy": "earliest"})).await, reversed);
    for (query, expected) in [
        (json!({"searchTerm": "PAYMENT 100%"}), vec![failed]),
        (json!({"searchTerm": "100_"}), vec![]),
        (
            json!({"severityLevels": ["error", "debug"]}),
            vec![cache, failed],
        ),
        (json!({"serviceNames": ["mail"]}), vec!["sent"]),
        (json!({"sessionId": "session-1"}), vec!["slow answer"]),
        (json!({"sessionId": ""}), vec![]),
        (json!({"personId": "5"}), vec![]),
        (
            json!({"dateRange": {"date_from": "-1h", "date_to": "-15s"}}),
            vec!["slow answer", failed],
        ),
        (
            json!({"dateRange": {"date_from": "-3h", "date_to": "-2h"}}),
            vec![],
        ),
        (
            filter("log_attribute", "user", "exact", json!(["ann", "eve"])),
            vec![failed],
        ),
        (
            filter("log_attribute", "user", "is_not", json!("ann")),
            vec!["sent", cache, "slow answer"],
        ),
        (
            filter("log_attribute", "user", "is_set", Value::Null),
            vec!["sent", failed],
        ),
        (
            filter("log_attribute", "user", "is_not_set", Value::Null),
            vec![cache, "slow answer"],
        ),
        (
            filter("log_attribute", "user", "exact", Value::Null),
            all.clone(),
        ),
        (
            filter("log_attribute", "status", "gt", json!(400)),
            vec![failed],
        ),
        (
            filter("log_attribute", "status", "lte", json!("200")),
            vec!["slow answer"],
        ),
        (
            filter("log_attribute", "ok", "exact", json!(true)),
            vec![cache],
        ),
        (
            filter("log_attribute", "user", "starts_with", json!("a")),
            vec![failed],
        ),
        (
            filter(
                "log_resource_attribute",
                "service.name",
                "icontains",
                json!("MA"),
            ),
            vec!["sent"],
        ),
        (
            filter("log", "message", "regex", json!("^s.*t$")),
            vec!["sent"],
        ),
        (
            filter("log", "message", "not_icontains", json!("e")),
            vec![],
        ),
        (
            filter("log", "severity_level", "is_not", json!(["info"])),
            vec![cache, "slow answer", failed],
        ),
        (
            filter("log", "trace_id", "exact", json!(trace)),
            vec![failed],
        ),
        (
            json!({"filterGroup": {"type": "AND", "values": [{"type": "OR", "values": [
                {"key": "user", "type": "log_attribute", "operator": "exact", "value": "bob"},
                {"key": "status", "type": "log_attribute", "operator": "exact", "value": 200},
            ]}]}}),
            vec!["sent", "slow answer"],
        ),
        (
            {
                let mut query = filter("log_attribute", "user", "exact", json!("ann"));
                query["excludeAttributes"] = true.into();
                query
            },
            vec![failed],
        ),
    ] {
        assert_eq!(s.found(query.clone()).await, expected, "{query}");
    }

    // One log has everything, in PostHog's form.
    let answer = s
        .ok(
            "POST",
            "logs/query",
            json!({"query": {"searchTerm": "payment"}}),
        )
        .await;
    let found = &answer["results"][0];
    assert_eq!(found["trace_id"], trace.to_ascii_uppercase());
    assert_eq!(found["span_id"], "B7AD6B7169203331");
    assert_eq!(found["attributes"], json!({"status": "500", "user": "ann"}));
    assert_eq!(found["resource_attributes"]["host"], "a1");
    assert_eq!(
        (&found["level"], &found["severity_number"]),
        (&"error".into(), &17.into())
    );
    assert_eq!(found["instrumentation_scope"], "app@2");
    assert!(found["timestamp"].as_str().unwrap().ends_with('Z'));
    assert!(found["resource_fingerprint"].is_string());

    // Pages.
    let mut seen = vec![];
    let mut after = Value::Null;
    loop {
        let query = json!({"query": {"limit": 1, "after": after}});
        let page = s.ok("POST", "logs/query/", query).await;
        seen.push(page["results"][0]["body"].as_str().unwrap().to_owned());
        after = page["nextCursor"].clone();
        assert_eq!(page["hasMore"], !after.is_null());
        if after.is_null() {
            break;
        }
    }
    assert_eq!(seen, all);

    // Only what is new for the live view.
    let checkpoint = &found["live_logs_checkpoint"];
    assert!(checkpoint.is_string(), "{found}");
    let live = json!({"liveLogsCheckpoint": Utc::now() + chrono::TimeDelta::hours(1)});
    assert!(s.found(live).await.is_empty());
    assert_eq!(
        s.found(json!({"liveLogsCheckpoint": checkpoint}))
            .await
            .len(),
        4
    );

    // Numbers next to the filters and in the chart.
    let bars = s.ok("POST", "logs/sparkline/", json!({"query": {}})).await;
    let sum = |severity: &str| -> u64 {
        let bars = bars.as_array().unwrap().iter();
        let bars = bars.filter(|bar| bar["severity"] == severity);
        bars.map(|bar| bar["count"].as_u64().unwrap()).sum()
    };
    assert_eq!(
        (sum("error"), sum("warn"), sum("debug"), sum("info")),
        (1, 1, 1, 1)
    );
    assert!(bars.as_array().unwrap().len() >= 50);
    let count = s
        .ok(
            "POST",
            "logs/count/",
            json!({"query": {"serviceNames": ["shop"]}}),
        )
        .await;
    assert_eq!(count["count"], 3);
    let query = json!({"query": {"facetField": "service_name", "serviceNames": ["shop"]}});
    let facets = s.ok("POST", "logs/facet_values/", query).await;
    let expected = json!([{"value": "shop", "count": 3}, {"value": "mail", "count": 1}]);
    assert_eq!(facets["results"], expected);
    let names = s
        .ok("GET", "logs/attributes/?search=user", Value::Null)
        .await;
    assert_eq!(names["results"][0]["name"], "user");
    assert_eq!(names["results"][0]["propertyFilterType"], "log_attribute");
    let path = "logs/values/?key=service.name&attribute_type=resource&value=";
    let values = s.ok("GET", path, Value::Null).await;
    assert_eq!(
        values["results"][0],
        json!({"id": "shop", "name": "shop", "count": 3})
    );
    assert_eq!(
        s.ok("GET", "logs/has_logs/", Value::Null).await["hasLogs"],
        true
    );
}

#[tokio::test]
async fn protobuf_with_gzip() {
    let s = setup().await;
    let text = |text: &str| {
        Some(AnyValue {
            value: Some(Any::Text(text.into())),
        })
    };
    let record = |index: u32| LogRecord {
        time_unix_nano: nanos(1).parse().unwrap(),
        severity_number: 13,
        body: text(&format!("log {index:03}")),
        attributes: vec![KeyValue {
            key: "n".into(),
            value: text(&index.to_string()),
        }],
        ..LogRecord::default()
    };
    let sent = LogsRequest {
        resource_logs: vec![ResourceLogs {
            resource: Some(Resource {
                attributes: vec![KeyValue {
                    key: "service.name".into(),
                    value: text("rust"),
                }],
            }),
            scope_logs: vec![ScopeLogs {
                scope: None,
                log_records: (0..500).map(record).collect(),
            }],
        }],
    };
    let mut gzip = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    gzip.write_all(&sent.encode_to_vec()).unwrap();
    let sent = Request::post(format!("/i/v1/logs?token={}", s.team.api_token))
        .header(header::CONTENT_TYPE, "application/x-protobuf")
        .header(header::CONTENT_ENCODING, "gzip")
        .body(Body::from(gzip.finish().unwrap()))
        .unwrap();
    let router = crate::routes()
        .split_for_parts()
        .0
        .with_state(s.context.clone());
    let answer = router.oneshot(sent).await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(
        answer.headers()[header::CONTENT_TYPE],
        "application/x-protobuf"
    );
    assert!(
        answer
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .is_empty()
    );
    drain(&s.context).await;
    let found = s
        .found(json!({"severityLevels": ["warn"], "orderBy": "earliest"}))
        .await;
    let expected: Vec<_> = (0..500).map(|index| format!("log {index:03}")).collect();
    assert_eq!(
        found, expected,
        "all of them, in the order in which they were sent"
    );
}

#[tokio::test]
async fn bad_uploads_are_refused() {
    let s = setup().await;
    let good = logs("a", vec![log(1, "info", "x", json!({}))]).to_string();
    let end = async || s.context.log.bounds(Stream::Logs).await.unwrap().end;
    let token = s.team.api_token.as_str();
    for (token, path, body, status) in [
        ("", "/i/v1/logs", good.as_str(), 401),
        ("phx_personal", "/i/v1/logs", &good, 401),
        ("phc_nobody", "/i/v1/logs", &good, 401),
        (token, "/i/v1/logs", "{\"resourceLogs\": 5}", 400),
        (token, "/i/v1/logs", "{\"resourceLogs\": [", 400),
        (token, "/i/v1/logs", "plain text", 400),
        (
            token,
            "/i/v1/traces",
            r#"{"resourceSpans":[{"scopeSpans":[{"spans":[{"traceId":"xyz"}]}]}]}"#,
            400,
        ),
        (token, "/i/v1/logs?backfill_days=1000", &good, 400),
        (token, "/i/v1/logs", "\u{1f}not gzip", 400),
    ] {
        let answer = send(&s.context, path, token, body.to_owned()).await;
        assert_eq!(answer.as_u16(), status, "{token} {body}");
    }
    let large = vec![b' '; crate::intake::LIMITS.sent + 1];
    assert_eq!(send(&s.context, "/i/v1/logs", token, large).await, 413);
    // Small, but it becomes a bomb: each row repeats the source.
    let mut bomb = logs("a", vec![json!({}); 30_000]);
    bomb["resourceLogs"][0]["resource"]["attributes"][0]["value"]["stringValue"] =
        "x".repeat(5000).into();
    assert_eq!(
        send(&s.context, "/i/v1/logs", token, bomb.to_string()).await,
        413
    );
    assert_eq!(end().await, 0, "nothing of this is stored");
    // Nothing to store is fine.
    assert_eq!(send(&s.context, "/i/v1/logs", token, "{}").await, 200);
    assert_eq!(send(&s.context, "/i/v1/logs", token, "").await, 200);
    assert_eq!(end().await, 0);

    // The database only looks at a pattern when there is a row.
    s.store(
        "/i/v1/logs",
        logs("a", vec![log(1, "info", "x", json!({"a": "b"}))]),
    )
    .await;
    for query in [
        json!({"query": 5}),
        json!({"query": {"dateRange": {"date_from": "soon"}}}),
        json!({"query": {"dateRange": {"date_from": "-1h", "date_to": "-2h"}}}),
        json!({"query": {"after": "x"}}),
        json!({"query": {"limit": 0}}),
        json!({"query": {"severityLevels": "error"}}),
        json!({"query": {"liveLogsCheckpoint": "now"}}),
        json!({"query": filter("log", "nothing", "exact", json!("1"))}),
        json!({"query": filter("person", "email", "exact", json!("1"))}),
        json!({"query": filter("log_attribute", "a", "gt", json!("many"))}),
        json!({"query": filter("log_attribute", "a", "within", json!("1"))}),
        json!({"query": filter("log_attribute", "a", "regex", json!("(["))}),
    ] {
        let auth = format!("Test {}", s.team.id);
        let (status, answer) = s.call(&auth, "POST", "logs/query/", query.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query} {answer}");
        assert!(answer["detail"].is_string());
    }
}

#[tokio::test]
async fn nobody_else_sees_them() {
    let s = setup().await;
    s.store(
        "/i/v1/logs",
        logs("a", vec![log(1, "info", "mine", json!({}))]),
    )
    .await;
    let theirs = logs(
        "b",
        vec![log(1, "info", "theirs", json!({"key": "secret"}))],
    );
    let token = s.other.api_token.clone();
    assert_eq!(
        send(&s.context, "/i/v1/logs", &token, theirs.to_string()).await,
        200
    );
    let spans =
        json!({"resourceSpans": [{"scopeSpans": [{"spans": [span(1, 0, "theirs", 5, 5)]}]}]});
    assert_eq!(
        send(&s.context, "/i/v1/traces", &token, spans.to_string()).await,
        200
    );
    drain(&s.context).await;

    assert_eq!(s.found(json!({})).await, ["mine"]);
    // An OR must not get around the team.
    let or = json!({"filterGroup": {"type": "OR", "values": [
        {"key": "message", "type": "log", "operator": "is_set"},
        {"key": "message", "type": "log", "operator": "is_not_set"}]}});
    assert_eq!(s.found(or).await, ["mine"]);
    let names = s.ok("GET", "logs/attributes/", Value::Null).await;
    assert_eq!(names["results"], json!([]));
    let path = format!("tracing/spans/trace/{TRACE}/");
    assert_eq!(s.ok("POST", &path, json!({})).await["results"], json!([]));

    let view = json!({"name": "x"});
    let stranger = format!("Test {}", s.other.id);
    let readonly = format!("Test {} member readonly", s.team.id);
    let member = format!("Test {} member", s.team.id);
    let days = json!({"retention_days": 3});
    for (auth, method, path, body, status) in [
        ("", "POST", "logs/query/", json!({}), 401),
        (&stranger, "POST", "logs/query/", json!({}), 404),
        (&stranger, "POST", "logs/sparkline/", json!({}), 404),
        (&stranger, "POST", "logs/count/", json!({}), 404),
        (&stranger, "POST", "logs/facet_values/", json!({}), 404),
        (&stranger, "GET", "logs/attributes/", json!({}), 404),
        (&stranger, "GET", "logs/values/?key=a", json!({}), 404),
        (&stranger, "GET", "logs/has_logs/", json!({}), 404),
        (&stranger, "GET", "logs/settings/", json!({}), 404),
        (&stranger, "GET", "logs/views/", json!({}), 404),
        (&stranger, "POST", "tracing/spans/query/", json!({}), 404),
        (&stranger, "POST", &path, json!({}), 404),
        (&stranger, "POST", "tracing/spans/count/", json!({}), 404),
        (
            &stranger,
            "POST",
            "tracing/spans/sparkline/",
            json!({}),
            404,
        ),
        (
            &stranger,
            "POST",
            "tracing/spans/duration-histogram/",
            json!({}),
            404,
        ),
        (
            &stranger,
            "GET",
            "tracing/spans/service-names/",
            json!({}),
            404,
        ),
        (&stranger, "GET", "tracing/spans/has_spans/", json!({}), 404),
        (&readonly, "POST", "logs/query/", json!({}), 200),
        (&readonly, "POST", "logs/views/", view.clone(), 403),
        (&readonly, "PATCH", "logs/settings/", days.clone(), 403),
        (&member, "PATCH", "logs/settings/", days.clone(), 403),
        (&member, "POST", "logs/views/", view, 201),
    ] {
        let (found, answer) = s.call(auth, method, path, body).await;
        assert_eq!(found.as_u16(), status, "{auth} {method} {path} {answer}");
    }
}

const TRACE: &str = "5b8efff798038103d269b633813fc60c";

/// Times in milliseconds: how long after the start of the trace, and how long it took.
fn span(id: u8, parent: u8, name: &str, start: i64, duration: i64) -> Value {
    let hex = |id: u8| {
        if id == 0 {
            String::new()
        } else {
            format!("{id:016x}")
        }
    };
    let start = (Utc::now().timestamp() - 60) * 1_000_000_000 + start * 1_000_000;
    json!({"traceId": TRACE, "spanId": hex(id), "parentSpanId": hex(parent), "name": name,
        "kind": "SPAN_KIND_SERVER", "startTimeUnixNano": start.to_string(),
        "endTimeUnixNano": (start + duration * 1_000_000).to_string(),
        "attributes": [], "status": {}})
}

#[tokio::test]
async fn traces_with_their_spans() {
    let s = setup().await;
    let mut failed = span(3, 1, "query", 30, 50);
    failed["status"] = json!({"code": 2, "message": "no such table"});
    failed["attributes"] = fields(&json!({"db.system": "postgres"}));
    failed["events"] = json!([{"timeUnixNano": failed["startTimeUnixNano"], "name": "exception",
        "attributes": [{"key": "exception.type", "value": {"stringValue": "SqlError"}}]}]);
    let mut other = span(9, 0, "GET /other", 0, 7);
    other["traceId"] = "ffffffffffffffffffffffffffffffff".into();
    let resource = json!({"attributes": fields(&json!({"service.name": "web"}))});
    // The two children overlap by 10 ms.
    let spans = json!([
        span(1, 0, "GET /", 0, 100),
        span(2, 1, "render", 20, 20),
        failed,
        other
    ]);
    let sent = json!({"resourceSpans": [{"resource": resource, "scopeSpans": [{"spans": spans}]}]});
    s.store("/i/v1/traces", sent).await;

    let list = async |query: Value| -> Vec<String> {
        let answer = s
            .ok("POST", "tracing/spans/query/", json!({"query": query}))
            .await;
        let spans = answer["results"].as_array().unwrap().iter();
        spans
            .map(|span| span["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let by_duration = json!({"orderBy": "duration"});
    assert_eq!(list(by_duration).await, ["GET /", "GET /other"]);
    let slow = filter("span", "duration", "gt", json!(50));
    assert_eq!(list(slow).await, ["GET /"]);
    let mut errors = json!({"statusCodes": [2], "rootSpans": false, "prefetchSpans": 10});
    assert_eq!(list(errors.clone()).await, ["GET /", "query", "render"]);
    errors["flatSpans"] = true.into();
    assert_eq!(list(errors).await, ["query"]);
    let mut database = filter("span_attribute", "db.system", "exact", json!("postgres"));
    database["flatSpans"] = true.into();
    assert_eq!(list(database).await, ["query"]);
    assert_eq!(
        list(json!({"serviceNames": ["mail"]})).await,
        Vec::<String>::new()
    );
    let answer = s.ok(
        "POST",
        "tracing/spans/query/",
        json!({"query": {"orderBy": "duration"}}),
    );
    let answer = answer.await;
    let root = &answer["results"][0];
    assert_eq!(root["trace_duration"], 100_000_000);
    assert_eq!(
        (&root["trace_span_count"], &root["trace_error_count"]),
        (&3.into(), &1.into())
    );
    assert_eq!(root["matched_filter"], 1);

    // Pages of traces.
    let page = s
        .ok(
            "POST",
            "tracing/spans/query/",
            json!({"query": {"limit": 1}}),
        )
        .await;
    let next = json!({"query": {"limit": 1, "after": page["nextCursor"]}});
    let next = s.ok("POST", "tracing/spans/query/", next).await;
    assert_eq!(
        (&page["hasMore"], &next["hasMore"]),
        (&true.into(), &false.into())
    );
    assert_ne!(
        page["results"][0]["trace_id"],
        next["results"][0]["trace_id"]
    );

    let trace = s
        .ok("POST", &format!("tracing/spans/trace/{TRACE}/"), json!({}))
        .await;
    let spans = trace["results"].as_array().unwrap();
    let names: Vec<_> = spans
        .iter()
        .map(|span| span["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["GET /", "render", "query"]);
    assert_eq!(spans[0]["self_time_nano"], 40_000_000);
    assert_eq!(
        spans[2]["events"][0]["attributes"]["exception.type"],
        "SqlError"
    );
    assert_eq!(spans[2]["status_message"], "no such table");
    assert_eq!(
        (&trace["hasMore"], &trace["nextOffset"]),
        (&false.into(), &Value::Null)
    );

    let count = s
        .ok("POST", "tracing/spans/count/", json!({"query": {}}))
        .await;
    assert_eq!(count, json!({"count": 4, "traceCount": 2}));
    let services = s
        .ok("GET", "tracing/spans/service-names/", Value::Null)
        .await;
    assert_eq!(services["results"], json!([{"name": "web"}]));
    let names = s.ok("GET", "tracing/spans/attributes/", Value::Null).await;
    assert_eq!(names["results"][0]["name"], "db.system");
    let lengths = s
        .ok(
            "POST",
            "tracing/spans/duration-histogram/",
            json!({"query": {}}),
        )
        .await;
    assert_eq!(lengths["results"].as_array().unwrap().len(), 2);
    let bars = s
        .ok("POST", "tracing/spans/sparkline/", json!({"query": {}}))
        .await;
    let bars = bars["results"].as_array().unwrap().iter();
    assert_eq!(
        bars.map(|bar| bar["count"].as_u64().unwrap()).sum::<u64>(),
        2
    );
    assert_eq!(
        s.ok("GET", "tracing/spans/has_spans/", Value::Null).await["hasSpans"],
        true
    );
}

/// Polls `work` until it has waited `count` times. `false`: it was not done yet.
async fn poll_times(work: impl Future<Output = ()>, mut count: usize) -> bool {
    let mut work = pin!(work);
    std::future::poll_fn(|cx| match work.as_mut().poll(cx) {
        Poll::Ready(()) => Poll::Ready(true),
        Poll::Pending if count == 0 => Poll::Ready(false),
        Poll::Pending => {
            count -= 1;
            Poll::Pending
        }
    })
    .await
}

/// Counts in all three tables: logs, spans, and logs with the attribute `n`.
async fn stored(s: &Setup) -> (u64, u64, u64) {
    let count = async |sql: &str| {
        let sql = format!("{sql} WHERE team_id = {}", s.team.id);
        let rows = s.context.clickhouse.statement(sql).execute().await.unwrap();
        std::str::from_utf8(&rows).unwrap().trim().parse().unwrap()
    };
    (
        count("SELECT count() FROM logs").await,
        count("SELECT count() FROM trace_spans").await,
        count("SELECT sumIf(attribute_count, attribute_key = 'n') FROM log_attributes").await,
    )
}

/// The consumer is dropped at each place where it waits, and starts again on the log from
/// the disk, as after a crash.
#[tokio::test(flavor = "multi_thread")]
async fn a_crash_neither_loses_nor_repeats() {
    let round = async |count: usize| {
        let mut s = setup().await;
        let dir = tempfile::tempdir().unwrap();
        let config = || disk_log::Config::new(dir.path(), 100 << 20);
        s.context.log = Arc::new(DiskLog::open(config()).await.unwrap());
        for upload in 0..3 {
            let record = |index| log(index, "info", "x", json!({"n": upload * 10 + index}));
            let body = logs("a", (0..5).map(record).collect()).to_string();
            assert_eq!(
                send(&s.context, "/i/v1/logs", &s.team.api_token, body).await,
                200
            );
            let spans = json!([span(1, 0, "a", 0, 5), span(2, 1, "b", 0, 5)]);
            let body = json!({"resourceSpans": [{"scopeSpans": [{"spans": spans}]}]});
            let body = body.to_string();
            assert_eq!(
                send(&s.context, "/i/v1/traces", &s.team.api_token, body).await,
                200
            );
        }
        let end = s.context.log.bounds(STREAM).await.unwrap().end;
        // It never ends by itself: with nothing left to do, it waits for new uploads.
        tokio::select! {
            _ = poll_times(consumer::run(&s.context, FAST), count) => {}
            () = stored_up_to(&s.context, end) => {}
        }
        s.context.log = Arc::new(MemoryLog::default());
        s.context.log = Arc::new(DiskLog::open(config()).await.unwrap());
        drain(&s.context).await;
        assert_eq!(stored(&s).await, (15, 6, 15), "stopped after {count}");
    };
    // More waits than a run has, so the last rounds stop after the end.
    use futures::StreamExt as _;
    let rounds = futures::stream::iter((0..40).map(round));
    rounds.buffer_unordered(4).collect::<Vec<()>>().await;
}

#[tokio::test]
async fn settings_retention_and_limit() {
    let mut s = setup().await;
    s.team.settings = json!({"logs_settings": {"retention_days": 30}});
    let teams = FakeTeams(vec![Arc::new(s.team.clone()), Arc::new(s.other.clone())]);
    s.context.auth = Arc::new(FakeAuth(teams.clone()));
    s.context.teams = Arc::new(teams);
    let copied = s.ok("GET", "logs/settings/", Value::Null).await;
    assert_eq!(
        (&copied["retention_days"], &copied["traces_retention_days"]),
        (&30.into(), &14.into())
    );
    let changed = json!({"retention_days": 3, "session_id_attribute_keys": ["sid"]});
    let changed = s.ok("PATCH", "logs/settings/", changed).await;
    assert_eq!(
        (
            &changed["retention_days"],
            &changed["traces_retention_days"]
        ),
        (&3.into(), &14.into())
    );
    let auth = format!("Test {}", s.team.id);
    for wrong in [
        json!({"retention_days": 0}),
        json!({"daily_limit_mb": -1}),
        json!({"session_id_attribute_keys": [""]}),
    ] {
        let (status, _) = s.call(&auth, "PATCH", "logs/settings/", wrong).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    // Two days old are allowed here, five are too old for what is kept.
    let records = vec![
        log(2 * 86_400, "info", "old", json!({"sid": "7"})),
        log(5 * 86_400, "info", "expired", json!({})),
        log(100 * 86_400, "info", "wrong clock", json!({})),
    ];
    s.store("/i/v1/logs?backfill_days=10", logs("a", records))
        .await;
    let week = json!({"date_from": "-7d"});
    let found = s.found(json!({"dateRange": week})).await;
    assert_eq!(found, ["wrong clock", "old"]);
    let found = s.found(json!({"dateRange": week, "sessionId": "7"})).await;
    assert_eq!(found, ["old"]);
    let kept = filter(
        "log_attribute",
        "posthog.original_timestamp",
        "is_set",
        Value::Null,
    );
    assert_eq!(s.found(kept).await, ["wrong clock"]);

    let changed = s
        .ok("PATCH", "logs/settings/", json!({"daily_limit_mb": 0}))
        .await;
    assert_eq!(changed["daily_limit_mb"], 0);
    assert!(changed["used_today_bytes"].as_u64().unwrap() > 0);
    let body = logs("a", vec![log(1, "info", "more", json!({}))]).to_string();
    let token = s.team.api_token.clone();
    assert_eq!(
        send(&s.context, "/i/v1/logs", &token, body.clone()).await,
        429
    );
    let changed = s
        .ok("PATCH", "logs/settings/", json!({"daily_limit_mb": null}))
        .await;
    assert_eq!(
        (&changed["daily_limit_mb"], &changed["retention_days"]),
        (&Value::Null, &3.into())
    );
    assert_eq!(send(&s.context, "/i/v1/logs", &token, body).await, 200);
}

#[tokio::test]
async fn logs_of_a_person() {
    let s = setup().await;
    let sent = vec![
        log(2, "info", "hers", json!({"posthogDistinctId": "ann"})),
        log(1, "info", "his", json!({"posthogDistinctId": "bob"})),
    ];
    s.store("/i/v1/logs", logs("a", sent)).await;
    let person = uuid::Uuid::new_v4();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO persons (team_id, uuid, created_at) VALUES ($1, $2, now()) RETURNING id",
    )
    .bind(s.team.id)
    .bind(person)
    .fetch_one(&s.context.postgres)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO person_distinct_ids (team_id, distinct_id, person_id) VALUES ($1, 'ann', $2)",
    )
    .bind(s.team.id)
    .bind(id)
    .execute(&s.context.postgres)
    .await
    .unwrap();
    assert_eq!(s.found(json!({"personId": person})).await, ["hers"]);
    assert_eq!(
        s.found(json!({"personId": uuid::Uuid::new_v4()})).await,
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn views_are_saved() {
    let s = setup().await;
    let view = json!({"name": "Errors", "filters": {"severityLevels": ["error"]}});
    let view = s.ok("POST", "logs/views/", view).await;
    let path = format!("logs/views/{}/", view["short_id"].as_str().unwrap());
    assert_eq!(view["created_by"]["id"], 1);
    let changed = s.ok("PATCH", &path, json!({"pinned": true})).await;
    assert_eq!(
        (&changed["name"], &changed["pinned"]),
        (&"Errors".into(), &true.into())
    );
    assert_eq!(changed["filters"], view["filters"]);
    assert_eq!(
        s.ok("GET", "logs/views/", Value::Null).await["results"][0],
        changed
    );
    assert_eq!(s.ok("GET", "tracing/views/", Value::Null).await["count"], 0);
    let auth = format!("Test {}", s.team.id);
    let (status, _) = s
        .call(&auth, "POST", "logs/views/", json!({"name": " "}))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    s.ok("DELETE", &path, Value::Null).await;
    let (status, _) = s.call(&auth, "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
