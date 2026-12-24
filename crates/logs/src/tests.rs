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
use app_core::log::{Consumer, Start, Stream};
use app_core::patterns::LeftOut;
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
use crate::mirror::{self, MIRRORED_BY, MIRRORED_ID};
use crate::otlp::{
    Any, AnyValue, KeyValue, LogRecord, LogsRequest, Resource, ResourceLogs, ScopeLogs,
    TracesRequest,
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

    // A link to one log.
    let link = json!({"logId": found["uuid"], "dateRange": {"date_from": "-1h"}});
    assert_eq!(s.found(link).await, [failed]);
    let auth = format!("Test {}", s.team.id);
    let bad = json!({"query": {"logId": "x"}});
    let (status, _) = s.call(&auth, "POST", "logs/query/", bad).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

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
    // One log with attributes of two bytes, each of which takes a hundred to read.
    let field = |tag: u8, inner: Vec<u8>| {
        let mut out = vec![tag << 3 | 2];
        prost::encoding::encode_varint(inner.len() as u64, &mut out);
        out.extend(inner);
        out
    };
    let attributes = [0x32, 0].repeat(3_500_000);
    let bomb = field(1, field(2, field(2, attributes)));
    assert_eq!(send(&s.context, "/i/v1/logs", token, bomb).await, 413);
    let time = Utc::now().timestamp_nanos_opt().unwrap();
    let lists = vec!["[]"; 2_000_000].join(",");
    let bomb = format!(
        r#"{{"resourceLogs":[{{"scopeLogs":[{{"logRecords":[{{"timeUnixNano":"{time}","attributes":[{lists}]}}]}}]}}]}}"#
    );
    assert_eq!(send(&s.context, "/i/v1/logs", token, bomb).await, 413);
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
async fn the_batches_of_exporters_are_taken() {
    let s = setup().await;
    let token = s.team.api_token.as_str();
    // The spans that the SDKs and the collector send at once are taken, also with many attributes.
    let many = |rows: usize, attributes: usize| {
        let field = |index| json!({"key": format!("http.request.header.{index}"), "value": {"stringValue": format!("value {index}")}});
        let fields: Vec<Value> = (0..attributes).map(field).collect();
        let time = Utc::now().timestamp_nanos_opt().unwrap().to_string();
        let ids = ("5b8efff798038103d269b633813fc60c", "eee19b7ec3c1b174");
        let span = json!({"traceId": ids.0, "spanId": ids.1, "name": "GET /orders", "kind": 2,
            "startTimeUnixNano": time, "endTimeUnixNano": time, "attributes": fields});
        let log = json!({"traceId": ids.0, "spanId": ids.1, "timeUnixNano": time,
            "body": {"stringValue": "GET /orders took 12 ms"}, "attributes": fields});
        let list = |row: Value| vec![row.to_string(); rows].join(",");
        (
            format!(
                r#"{{"resourceSpans":[{{"scopeSpans":[{{"spans":[{}]}}]}}]}}"#,
                list(span)
            ),
            format!(
                r#"{{"resourceLogs":[{{"scopeLogs":[{{"logRecords":[{}]}}]}}]}}"#,
                list(log)
            ),
        )
    };
    for (rows, attributes) in [(8192, 20), (8192, 10), (512, 128)] {
        let (spans, logs) = many(rows, attributes);
        let proto: TracesRequest = crate::otlp::parse(spans.as_bytes()).unwrap();
        let proto_logs: LogsRequest = crate::otlp::parse(logs.as_bytes()).unwrap();
        for (path, body) in [
            ("/i/v1/traces", proto.encode_to_vec()),
            ("/i/v1/traces", spans.into_bytes()),
            ("/i/v1/logs", proto_logs.encode_to_vec()),
            ("/i/v1/logs", logs.into_bytes()),
        ] {
            let size = body.len();
            // As the collector does. Unpacked, one may have 8 MB.
            let mut gzip = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
            gzip.write_all(&body).unwrap();
            let status = send(&s.context, path, token, gzip.finish().unwrap()).await;
            assert_eq!(
                status, 200,
                "{path}: {rows} rows with {attributes}, {size} bytes"
            );
        }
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
        (
            &stranger,
            "POST",
            "logs/alert_query/",
            json!({"query": {}}),
            404,
        ),
        (
            &stranger,
            "POST",
            "logs/patterns/",
            json!({"query": {}}),
            404,
        ),
        (&stranger, "POST", "logs/group_by/", json!({}), 404),
        (&stranger, "POST", "logs/simulate_alert/", json!({}), 404),
        (&stranger, "POST", "logs/services/", json!({}), 404),
        (&stranger, "POST", "logs/count-ranges/", json!({}), 404),
        (&stranger, "POST", "logs/group-by/", json!({}), 404),
        (&stranger, "POST", "logs/impact/", json!({}), 404),
        (&stranger, "POST", "logs/patterns_diff/", json!({}), 404),
        (&stranger, "POST", "logs/context/", json!({}), 404),
        (&stranger, "POST", "logs/anomalies/scan/", json!({}), 404),
        (
            &stranger,
            "POST",
            "logs/anomalies/series_bands/",
            json!({}),
            404,
        ),
        (
            &stranger,
            "POST",
            "tracing/spans/service_health/",
            json!({}),
            404,
        ),
        (
            &stranger,
            "POST",
            "tracing/spans/aggregate/",
            json!({}),
            404,
        ),
        (
            &stranger,
            "POST",
            "tracing/spans/attribute-breakdown/",
            json!({}),
            404,
        ),
        (&stranger, "POST", "tracing/spans/tree/", json!({}), 404),
        (&stranger, "GET", "logs/sampling_rules/", json!({}), 404),
        (&stranger, "POST", "tracing/spans/query/", json!({}), 404),
        (&stranger, "POST", &path, json!({}), 404),
        (
            &stranger,
            "POST",
            "tracing/spans/operations/",
            json!({}),
            404,
        ),
        (
            &stranger,
            "POST",
            "tracing/spans/latency-heatmap/",
            json!({}),
            404,
        ),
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

    // The box to search in takes names, and ids of traces.
    let named = json!({"searchTerm": "REND", "flatSpans": true});
    assert_eq!(list(named).await, ["render"]);
    let by_id = json!({"searchTerm": TRACE, "flatSpans": true, "orderDirection": "ASC"});
    assert_eq!(list(by_id).await, ["GET /", "render", "query"]);

    let operations = s
        .ok("POST", "tracing/spans/operations/", json!({"query": {}}))
        .await;
    let found = operations["results"].as_array().unwrap();
    let names: Vec<_> = found
        .iter()
        .map(|one| one["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["GET /", "query", "render", "GET /other"]);
    assert_eq!(found[1]["service_name"], "web");
    assert_eq!(
        (&found[1]["count"], &found[1]["error_count"]),
        (&1.into(), &1.into())
    );
    assert_eq!(found[1]["total_duration_nano"], 50_000_000);
    let median = found[1]["p50_duration_nano"].as_f64().unwrap();
    assert!((median - 5e7).abs() < 1e3, "{median}");
    assert_eq!(
        (&operations["seconds"], &operations["hasMore"]),
        (&3600.into(), &false.into())
    );

    let ask =
        async |path: &str, body: Value| s.ok("POST", &format!("tracing/spans/{path}/"), body).await;
    let answer = ask(
        "aggregate",
        json!({"query": {"limit": 1, "includeHealth": true}}),
    )
    .await;
    let first = &answer["results"][0];
    assert_eq!(
        (&first["name"], &first["health_status"]),
        (&json!("GET /"), &json!("new"))
    );
    assert_eq!(
        (&answer["has_more"], &answer["next_offset"]),
        (&json!(true), &json!(1))
    );
    assert_eq!(answer["compare"], Value::Null);
    let compared = json!({"query": {"compareFilter": {"compare": true, "compare_to": "-1d"}}});
    assert_eq!(ask("aggregate", compared).await["compare"], json!([]));

    let answer = ask("service_health", json!({"query": {"spanScope": "all"}})).await;
    let web = &answer["services"][0];
    assert_eq!(
        (&web["service"], &web["requests"]),
        (&json!("web"), &json!(4))
    );
    assert_eq!(
        (&web["status"], &web["error_rate_pct"]),
        (&json!("new"), &json!(25.0))
    );

    let query = json!({"breakdownKey": "db.system", "breakdownType": "span_attribute",
        "orderBy": "error_count"});
    let answer = ask("attribute-breakdown", json!({"query": query})).await;
    let first = &answer["results"][0];
    assert_eq!(
        (&first["value"], &first["error_count"]),
        (&json!("postgres"), &json!(1))
    );

    let query = json!({"spanName": "GET /", "serviceName": "web"});
    let answer = ask("tree", json!({"query": query})).await;
    let edges = answer["results"].as_array().unwrap().iter();
    let edges = edges.map(|one| {
        let name = |name: &str| one[name].as_str().unwrap().to_owned();
        (
            name("parent_name"),
            name("name"),
            one["calls_per_parent_invocation"].clone(),
        )
    });
    let edges: Vec<_> = edges.collect();
    assert_eq!(edges.len(), 3, "{edges:?}");
    assert_eq!(edges[0], ("<ROOT>".into(), "GET /".into(), Value::Null));
    let (status, _) = s
        .call(
            &format!("Test {}", s.team.id),
            "POST",
            "tracing/spans/tree/",
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let query = json!({"query": {"rootSpans": false}});
    let map = s.ok("POST", "tracing/spans/latency-heatmap/", query).await;
    let cells = map["results"].as_array().unwrap();
    let sum = |name: &str| -> u64 { cells.iter().map(|one| one[name].as_u64().unwrap()).sum() };
    assert_eq!((sum("count"), sum("error_count")), (4, 1));
    let step = map["step"].as_i64().unwrap();
    assert!(
        cells
            .iter()
            .all(|one| one["time"].as_i64().unwrap() % step == 0)
    );

    let count = s
        .ok("POST", "tracing/spans/count/", json!({"query": {}}))
        .await;
    assert_eq!(count, json!({"count": 4, "traceCount": 2}));
    // The span that failed counts for its trace, also if it is not the first one of it.
    let failed = json!({"query": {"rootSpans": false, "statusCodes": [2]}});
    let count = s.ok("POST", "tracing/spans/count/", failed).await;
    assert_eq!(count, json!({"count": 1, "traceCount": 1}));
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
    let lengths = lengths["results"].as_array().unwrap().iter();
    let lengths: Vec<_> = lengths
        .map(|bar| bar["bucket_ns"].as_u64().unwrap())
        .collect();
    assert_eq!(lengths, [5_000_000, 100_000_000]);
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
            // Not the same each time, or they would be repeats.
            let name = format!("a{upload}");
            let spans = json!([span(1, 0, &name, 0, 5), span(2, 1, "b", 0, 5)]);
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

const MIRROR: mirror::Settings = mirror::Settings {
    read_bytes: 1 << 20,
    retry: Duration::from_millis(60),
    timeout: Duration::from_millis(500),
    check: Duration::from_millis(50),
};

async fn with_mirror(context: &mut Context, url: &str) {
    let mut config = (*context.config).clone();
    config.mirror = Some(app_core::config::Mirror {
        url: url.into(),
        marker: "m-1".into(),
    });
    context.config = Arc::new(config);
    // As when both run at the same time: the log keeps what the mirror still needs.
    let mirror = context
        .log
        .register(STREAM, Consumer::Mirror, Start::Oldest);
    mirror.await.unwrap();
}

/// Runs the mirror until it has sent everything, or has given up on it.
async fn forward(context: &Context) {
    let end = context.log.bounds(STREAM).await.unwrap().end;
    let sent = async {
        loop {
            let position = context.log.position(STREAM, Consumer::Mirror).await;
            if position.is_ok_and(|position| position.committed >= end) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let limited = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::select! {
            () = sent => {}
            () = mirror::run(context, MIRROR) => {}
        }
    });
    limited.await.expect("the mirror does not get on");
}

fn unpacked(request: &wiremock::Request) -> Vec<u8> {
    assert_eq!(request.headers["content-encoding"], "gzip");
    assert_eq!(request.headers["x-mirrored-by"], "m-1");
    let mut body = Vec::new();
    let mut unpack = flate2::read::GzDecoder::new(&*request.body);
    std::io::Read::read_to_end(&mut unpack, &mut body).unwrap();
    body
}

fn value_of(attributes: &[KeyValue], key: &str) -> String {
    let mut found = attributes.iter().filter(|one| one.key == key);
    let value = found.next().unwrap().value.clone().unwrap();
    assert!(found.next().is_none());
    value.into_text()
}

/// Id and time of the rows here, in the order of their ids.
async fn rows(s: &Setup, table: &str) -> Vec<(String, i64)> {
    let sql = format!(
        "SELECT toString(uuid) AS id, toUnixTimestamp64Micro(timestamp) AS time FROM {table} \
         WHERE team_id = {} ORDER BY uuid",
        s.team.id
    );
    #[derive(serde::Deserialize)]
    struct Row {
        id: String,
        time: i64,
    }
    let rows: Vec<Row> = s.context.clickhouse.statement(sql).rows().await.unwrap();
    rows.into_iter().map(|row| (row.id, row.time)).collect()
}

async fn warnings(s: &Setup, reason: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM ingestion_warnings, jsonb_array_elements(sample->'ranges') one \
         WHERE type = 'mirror_given_up' AND one->>'stream' = 'logs' AND one->>'reason' = $1 \
         AND (one->>'from')::timestamptz > now() - interval '1 minute'",
    )
    .bind(reason)
    .fetch_one(&s.context.postgres)
    .await
    .unwrap()
}

#[tokio::test]
async fn the_mirror_sends_everything_with_marks() {
    let mut s = setup().await;
    let server = wiremock::MockServer::start().await;
    let ok = wiremock::ResponseTemplate::new(200);
    // It is away at first.
    let busy = wiremock::ResponseTemplate::new(503);
    let any = || wiremock::Mock::given(wiremock::matchers::any());
    any()
        .respond_with(busy)
        .up_to_n_times(2)
        .mount(&server)
        .await;
    any().respond_with(ok).mount(&server).await;
    with_mirror(&mut s.context, &server.uri()).await;

    let mut late = log(
        0,
        "info",
        "no time",
        json!({"a": 1, "$mirrored_uuid": "fake"}),
    );
    late["timeUnixNano"] = Value::Null;
    let mut old = log(0, "info", "far off", json!({}));
    old["timeUnixNano"] = "1000000000000000000".into();
    let body = logs(
        "shop",
        vec![log(5, "error", "first", json!({"n": 7})), late, old],
    );
    s.store("/i/v1/logs", body).await;
    let mut one = span(1, 0, "a", 0, 5);
    one["links"] = json!([{"traceId": "0af7651916cd43dd8448eb211c80319c",
        "spanId": "b7ad6b7169203331", "traceState": "k=v"}]);
    one["droppedEventsCount"] = 3.into();
    let body = json!({"resourceSpans": [{"scopeSpans": [{"spans": [one]}]}]});
    s.store("/i/v1/traces", body).await;
    forward(&s.context).await;

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 4);
    let token = format!("Bearer {}", s.team.api_token);
    assert!(
        requests
            .iter()
            .all(|one| one.headers["authorization"] == token.as_str())
    );
    let of = |path: &str| {
        let mut found = requests.iter().rev().filter(|one| one.url.path() == path);
        unpacked(found.next().unwrap())
    };
    let sent = LogsRequest::decode(&*of("/i/v1/logs")).unwrap();
    let group = &sent.resource_logs[0];
    let resource = &group.resource.as_ref().unwrap().attributes;
    assert_eq!(value_of(resource, MIRRORED_BY), "m-1");
    assert_eq!(value_of(resource, "service.name"), "shop");
    let records = &group.scope_logs[0].log_records;
    let pairs = records.iter().map(|record| {
        let time = (record.time_unix_nano / 1000).cast_signed();
        (value_of(&record.attributes, MIRRORED_ID), time)
    });
    assert_eq!(pairs.collect::<Vec<_>>(), rows(&s, "logs").await);
    assert_eq!(value_of(&records[0].attributes, "n"), "7");
    let original = value_of(&records[2].attributes, "posthog.original_timestamp");
    assert!(original.starts_with("2001-09-09"), "{original}");

    let sent = TracesRequest::decode(&*of("/i/v1/traces")).unwrap();
    let span = &sent.resource_spans[0].scope_spans[0].spans[0];
    let time = (span.start_time_unix_nano / 1000).cast_signed();
    let pair = (value_of(&span.attributes, MIRRORED_ID), time);
    assert_eq!([pair], *rows(&s, "trace_spans").await);
    assert_eq!(
        (
            span.links[0].trace_state.as_str(),
            span.dropped_events_count
        ),
        ("k=v", 3)
    );

    // What the other side sends back is not taken again.
    let back = Request::post("/i/v1/logs")
        .header(header::AUTHORIZATION, token)
        .header("X-Mirrored-By", "m-1")
        .body(Body::from("{}"))
        .unwrap();
    assert_eq!(request(&s.context, back).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_mirror_does_not_repeat_what_may_have_arrived() {
    let mut s = setup().await;
    let server = wiremock::MockServer::start().await;
    let slow = wiremock::ResponseTemplate::new(200).set_delay(Duration::from_secs(2));
    let any = wiremock::Mock::given(wiremock::matchers::any());
    any.respond_with(slow).mount(&server).await;
    with_mirror(&mut s.context, &server.uri()).await;
    let before = warnings(&s, "no clear answer").await;
    s.store(
        "/i/v1/logs",
        logs("a", vec![log(1, "info", "x", json!({}))]),
    )
    .await;
    forward(&s.context).await;
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    assert!(warnings(&s, "no clear answer").await > before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mirror_that_is_away_does_not_fill_the_disk() {
    let mut s = setup().await;
    let dir = tempfile::tempdir().unwrap();
    // Nobody listens there.
    let mut config = (*s.context.config).clone();
    config.data_dir = dir.path().to_owned();
    config.log_max_bytes = 50_000;
    s.context.config = Arc::new(config);
    let mut disk = disk_log::Config::new(dir.path().join("log"), 100 << 20);
    // Only whole files count.
    disk.segment_bytes = 4096;
    s.context.log = Arc::new(DiskLog::open(disk).await.unwrap());
    with_mirror(&mut s.context, "http://127.0.0.1:9").await;
    let before = warnings(&s, "the log was nearly full").await;
    // It does not get smaller when it is compressed.
    for _ in 0..4 {
        let noise: String = (0..200).map(|_| uuid::Uuid::new_v4().to_string()).collect();
        let body = logs("a", vec![log(1, "info", &noise, json!({}))]);
        let status = send(
            &s.context,
            "/i/v1/logs",
            &s.team.api_token,
            body.to_string(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    drain(&s.context).await;
    let given_up = async {
        while warnings(&s, "the log was nearly full").await == before {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let limited = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::select! {
            () = given_up => {}
            () = mirror::run(&s.context, MIRROR) => {}
        }
    });
    limited.await.expect("the mirror does not give way");
    assert_eq!(stored(&s).await.0, 4, "nothing is lost here");
}

/// Alerts count what the page shows.
#[tokio::test]
async fn a_filter_as_sql_finds_the_same() {
    use app_query::execute::{Database, Limits, execute};
    use app_query::hogql::{Environment, Options, compile, parse_query};
    let s = setup().await;
    let odd = "it's 100%_ \\ {x:String}";
    let mut last = log(8, "warn", "none", json!({"a\\'b": "end\\"}));
    last["traceId"] = "0af7651916cd43dd8448eb211c80319c".into();
    last["eventName"] = "paid".into();
    let sent = vec![
        log(5, "error", odd, json!({"n": 7, "a": "x", "o'k": "y"})),
        log(6, "error", "Plain", json!({"n": 20, "a": ""})),
        log(7, "info", "other", json!({"a": "xy"})),
        last,
        log(20_000, "error", "too old", json!({"a": "x"})),
    ];
    s.store("/i/v1/logs", logs("shop", sent)).await;
    let one = |operator, value| filter("log_attribute", "a", operator, value);
    let either = |values: Value| json!({"filterGroup": {"type": "OR", "values": values}});
    let cases = [
        (json!({}), 4),
        (json!({"severityLevels": ["error", "warn"]}), 3),
        (json!({"serviceNames": ["mail"]}), 0),
        (json!({"searchTerm": "PLAIN"}), 1),
        (json!({"searchTerm": odd}), 1),
        (one("exact", json!(["x"])), 1),
        (one("is_not", json!(["x"])), 3),
        (one("icontains", json!("X")), 2),
        (one("not_icontains", json!("x")), 2),
        (one("regex", json!("^x$")), 1),
        (one("not_regex", json!("^x$")), 3),
        (one("is_set", Value::Null), 3),
        (one("is_not_set", Value::Null), 1),
        (filter("log_attribute", "n", "gt", json!(7)), 1),
        (filter("log_attribute", "n", "lte", json!("7")), 1),
        (filter("log_attribute", "o'k", "exact", json!("y")), 1),
        (filter("log_attribute", "a\\'b", "exact", json!("end\\")), 1),
        (filter("log_attribute", "a\\'b", "is_set", Value::Null), 1),
        (
            filter(
                "log",
                "trace_id",
                "exact",
                json!("0af7651916cd43dd8448eb211c80319c"),
            ),
            1,
        ),
        (filter("log", "event_name", "exact", json!("paid")), 1),
        (
            filter("log_resource_attribute", "host", "exact", json!("a1")),
            4,
        ),
        (filter("log", "message", "starts_with", json!("oth")), 1),
        (
            either(json!([{"key": "a", "type": "log_attribute", "value": "x"},
            {"key": "level", "type": "log", "value": "warn"}])),
            2,
        ),
    ];
    for (query, expected) in cases {
        let mut asked = query.clone();
        asked["windowMinutes"] = 30.into();
        let answer = s
            .ok("POST", "logs/alert_query/", json!({"query": asked}))
            .await;
        let sql = answer["query"].as_str().unwrap();
        let env = Environment::new(s.team.id);
        let compiled =
            parse_query(sql).and_then(|query| compile(&query, &env, &Options::default()));
        let compiled = compiled.unwrap_or_else(|error| panic!("{sql}: {error:?}"));
        let database = Database::of(&s.context);
        let rows = execute(&database, &compiled, env.timezone, Limits::default()).await;
        let count = rows.unwrap_or_else(|error| panic!("{sql}: {error:?}")).rows[0][0].clone();
        assert_eq!(count, json!(expected), "{sql}");
        assert_eq!(s.found(query).await.len(), expected, "{sql}");
    }
    let auth = format!("Test {}", s.team.id);
    for query in [json!({"personId": "x"}), json!({"windowMinutes": 0})] {
        let body = json!({"query": query});
        let (status, _) = s.call(&auth, "POST", "logs/alert_query/", body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}

/// "3 of the last 5 checks" of PostHog.
#[tokio::test]
async fn bad_checks_are_counted() {
    use crate::hogql::{Checks, bad_checks};
    use app_query::execute::{Database, Limits, execute};
    use app_query::hogql::{Environment, Options, compile, parse_query};
    let s = setup().await;
    // In checks of the last 5 minutes, 5 minutes apart: 2, 0, 3, 1 and 0 logs.
    let ago = [60, 120, 660, 700, 720, 1000];
    let sent = ago.map(|ago| log(ago, "error", "x", json!({})));
    s.store("/i/v1/logs", logs("shop", sent.to_vec())).await;
    for (is_above, limit, every, count, expected) in [
        (true, 0, 5, 5, 3),
        (true, 1, 5, 5, 2),
        (true, 1, 5, 2, 1),
        // The latest check is good, so the others do not count.
        (true, 2, 5, 5, 0),
        (false, 3, 5, 5, 4),
        (false, 2, 5, 5, 0),
    ] {
        let checks = Checks {
            minutes: 5,
            every,
            count,
            is_above,
            limit,
        };
        let sql = bad_checks(&json!({"severityLevels": ["error"]}), &checks).unwrap();
        let query = parse_query(&sql).unwrap();
        let env = Environment::new(s.team.id);
        let compiled = compile(&query, &env, &Options::default());
        let compiled = compiled.unwrap_or_else(|error| panic!("{sql}: {error:?}"));
        let database = Database::of(&s.context);
        let rows = execute(&database, &compiled, env.timezone, Limits::default()).await;
        let rows = rows.unwrap_or_else(|error| panic!("{sql}: {error:?}")).rows;
        assert_eq!(rows, [[json!(expected)]], "{sql}");
    }
}

#[tokio::test]
async fn an_alert_is_tried_on_the_past() {
    let s = setup().await;
    let sent = (0..5).map(|n| log(600 + n, "error", "x", json!({})));
    s.store("/i/v1/logs", logs("shop", sent.collect())).await;
    let query = |threshold: i64| {
        json!({"query": {"threshold": threshold, "windowMinutes": 5, "everyMinutes": 1,
            "dateRange": {"date_from": "-1h"}, "severityLevels": ["error"]}})
    };
    let found = s.ok("POST", "logs/simulate_alert/", query(4)).await;
    assert_eq!(
        (&found["fire_count"], &found["resolve_count"]),
        (&json!(1), &json!(1)),
        "{found}"
    );
    assert_eq!(found["incidents"][0]["worst"], 5);
    // The five can be in two minutes.
    let seconds = found["firing_seconds"].as_i64().unwrap();
    assert!((240..=300).contains(&seconds), "{seconds}");
    let points = found["points"].as_array().unwrap();
    assert!((59..=61).contains(&points.len()), "{}", points.len());
    let quiet = s.ok("POST", "logs/simulate_alert/", query(5)).await;
    assert_eq!(quiet["fire_count"], 0);

    let auth = format!("Test {}", s.team.id);
    for query in [
        json!({}),
        json!({"threshold": 1, "datapoints": 3, "periods": 2}),
        json!({"threshold": 1, "dateRange": {"date_from": "-30d"}}),
    ] {
        let body = json!({"query": query});
        let (status, _) = s.call(&auth, "POST", "logs/simulate_alert/", body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let query = json!({"query": {"periods": 3, "threshold": 4, "everyMinutes": 5}});
    let answer = s.ok("POST", "logs/alert_query/", query).await;
    assert!(answer["query"].as_str().unwrap().contains("bad_checks"));
}

/// What assistants ask: whom an error reaches, which service got worse, what came with it.
#[tokio::test]
async fn logs_are_summed_up() {
    let s = setup().await;
    let trace = "0af7651916cd43dd8448eb211c80319c";
    let mut failed = log(
        60,
        "error",
        "payment failed",
        json!({"order_id": "o-1", "sessionId": "s-1", "distinctId": "ann"}),
    );
    failed["traceId"] = trace.into();
    failed["spanId"] = "b7ad6b7169203331".into();
    let shop = vec![
        log(
            62,
            "info",
            "order begins",
            json!({"order_id": "o-1", "sessionId": "s-1"}),
        ),
        failed,
        log(20, "info", "order begins", json!({"order_id": "o-2"})),
    ];
    s.store("/i/v1/logs", logs("shop", shop)).await;
    let mail = vec![log(59, "info", "sent", json!({"order_id": "o-1"}))];
    s.store("/i/v1/logs", logs("mail", mail)).await;
    let ask = async |path: &str, query: Value| {
        let path = format!("logs/{path}/");
        s.ok("POST", &path, json!({"query": query})).await
    };

    let answer = ask("services", json!({"compare": "previous_period"})).await;
    let services = answer["services"].as_array().unwrap();
    let shop = &services[0];
    assert_eq!(
        (&shop["service_name"], &shop["log_count"]),
        (&json!("shop"), &json!(3))
    );
    assert_eq!(
        (&shop["status"], &shop["error_rate_pct"]),
        (&json!("new"), &json!(33.3))
    );
    assert_eq!(answer["summary"]["status_counts"], json!({"new": 2}));
    let answer = ask("services", json!({"serviceNameSearch": "SHO"})).await;
    assert_eq!(answer["total_services"], 1);
    assert_eq!(answer["services"][0]["status"], "degraded");

    let answer = ask("impact", json!({})).await;
    assert_eq!(
        (&answer["total"], &answer["logsWithSessionId"]),
        (&json!(4), &json!(2))
    );
    assert_eq!(
        (&answer["sessions"], &answer["users"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(answer["topSessions"], json!([{"value": "s-1", "count": 2}]));
    assert_eq!(
        answer["personGroupKey"],
        json!({"source": "log", "key": "distinctId"})
    );

    let by = json!([{"key": "service_name", "source": "column"},
        {"key": "order_id", "source": "log"}]);
    let answer = ask("group-by", json!({"groupBys": by, "limit": 1})).await;
    assert_eq!(answer["groups"][0]["values"], json!(["shop", "o-1"]));
    assert_eq!(
        (&answer["total_groups"], &answer["total_logs"]),
        (&json!(3), &json!(4))
    );
    assert_eq!(answer["truncated"], true);

    let answer = ask("count-ranges", json!({})).await;
    let ranges = answer["ranges"].as_array().unwrap().iter();
    let counts = ranges.map(|one| one["count"].as_u64().unwrap());
    assert_eq!(
        (counts.sum::<u64>(), &answer["interval"]),
        (4, &json!("5m"))
    );

    let answer = ask("patterns_diff", json!({})).await;
    let kinds = answer["entries"].as_array().unwrap().iter();
    let mut kinds: Vec<_> = kinds
        .map(|one| one["classification"].as_str().unwrap())
        .collect();
    kinds.dedup();
    assert_eq!(kinds, ["new"], "{answer}");
    // What comes next can be asked as it is.
    let found = s.found(answer["next"][0]["query"].clone()).await;
    assert!(!found.is_empty());

    // The error, then its trace, then its order in all services.
    let query = json!({"severityLevels": ["error"]});
    let error = ask("query", query).await["results"][0].clone();
    let anchor = json!({"logUuid": error["uuid"], "timestamp": error["timestamp"]});
    let answer = ask("context", json!({"anchor": anchor, "limit": 1})).await;
    assert_eq!(answer["timeline"][0]["body"], "order begins", "{answer}");
    assert_eq!(answer["anchor"]["services"], json!(["shop"]));
    assert!((answer["timeline"][0]["t_offset_ms"].as_f64().unwrap() + 2000.0).abs() < 500.0);
    let keys = answer["correlation_keys"].as_array().unwrap();
    let order = keys.iter().find(|one| one["key"] == "order_id").unwrap();
    assert_eq!(
        (&order["value"], &order["log_count"]),
        (&json!("o-1"), &json!(3))
    );
    assert_eq!(answer["truncated"], true);
    let next = ask("context", answer["next"][0]["query"].clone()).await;
    assert_eq!(next["timeline"][0]["body"], "payment failed");
    assert_eq!(next["timeline"][0]["attrs"], "");
    let whole = ask("context", answer["next"][1]["query"].clone()).await;
    assert_eq!(whole["anchor"]["type"], "trace", "{whole}");
    assert_eq!(whole["spans_summary"]["span_count"], 0);
    let order = ask("context", answer["next"][2]["query"].clone()).await;
    let bodies = order["timeline"].as_array().unwrap().iter();
    let bodies: Vec<_> = bodies.map(|line| line["body"].as_str().unwrap()).collect();
    assert_eq!(bodies, ["order begins", "payment failed", "sent"]);

    // Too young for any band. Only whole parts of five minutes count, and all others may be in the
    // one that is not over.
    let older = vec![log(400, "info", "order begins", json!({}))];
    s.store("/i/v1/logs", logs("shop", older)).await;
    let time =
        json!({"date_from": Utc::now() - chrono::TimeDelta::hours(1), "date_to": Utc::now()});
    let watched = json!({"serviceName": "shop", "dateRange": time});
    let answer = s.ok("POST", "logs/anomalies/scan/", watched.clone()).await;
    assert_eq!(answer["issues"], json!([]));
    assert_eq!(answer["series"][0]["stage"], "insufficient", "{answer}");
    let answer = s.ok("POST", "logs/anomalies/series_bands/", watched).await;
    assert_eq!(answer["interval_minutes"], 5);
    assert_eq!(answer["series"][0]["baseline_weeks"], 0, "{answer}");

    let auth = format!("Test {}", s.team.id);
    for (path, body) in [
        ("logs/services/", json!({"query": {"compare": "last_year"}})),
        ("logs/count-ranges/", json!({"query": {"targetBuckets": 0}})),
        (
            "logs/group-by/",
            json!({"query": {"groupBys": [{"key": "a", "source": "x"}]}}),
        ),
        ("logs/context/", json!({"query": {}})),
        ("logs/anomalies/scan/", json!({})),
        (
            "logs/anomalies/series_bands/",
            json!({"serviceName": "a", "intervalMinutes": 7}),
        ),
    ] {
        let (status, answer) = s.call(&auth, "POST", path, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path} {answer}");
    }
}

#[tokio::test]
async fn columns_and_patterns() {
    let s = setup().await;
    let mut sent: Vec<_> = (0..5)
        .map(|n| {
            log(
                n,
                "error",
                &format!("took {n} ms"),
                json!({"n": n, "http.path": "/a"}),
            )
        })
        .collect();
    sent.push(log(9, "info", r#"{"user": {"id": 7}}"#, json!({})));
    s.store("/i/v1/logs", logs("shop", sent)).await;
    let columns = json!([
        "attributes.http.path",
        "resource_attributes.host",
        "body.user.id"
    ]);
    let query = json!({"query": {"customColumns": columns, "excludeAttributes": true}});
    let answer = s.ok("POST", "logs/query/", query).await;
    assert_eq!(answer["columns"], columns);
    let (first, last) = (&answer["results"][0], &answer["results"][5]);
    assert_eq!(first["attributes.http.path"], "/a");
    assert_eq!(first["resource_attributes.host"], "a1");
    assert_eq!(
        (&first["body.user.id"], &last["body.user.id"]),
        (&Value::Null, &json!(7))
    );
    let auth = format!("Test {}", s.team.id);
    let bad = json!({"query": {"customColumns": ["sleep(3)"]}});
    let (status, _) = s.call(&auth, "POST", "logs/query/", bad).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let by = json!([{"type": "log", "key": "severity_text"},
        {"type": "log_attribute", "key": "http.path"}]);
    let query = json!({"query": {"groupBys": by, "limit": 1}});
    let groups = s.ok("POST", "logs/group_by/", query).await;
    assert_eq!(
        (&groups["group_count"], &groups["log_count"]),
        (&json!(2), &json!(6))
    );
    let first = &groups["results"][0];
    assert_eq!(first["values"], json!(["error", "/a"]));
    assert_eq!(
        (&first["log_count"], &first["error_count"]),
        (&json!(5), &json!(5))
    );
    let query = json!({"query": {"groupBys": by, "orderDirection": "ASC"}});
    let groups = s.ok("POST", "logs/group_by/", query).await;
    assert_eq!(groups["results"][0]["values"], json!(["info", ""]));
    for query in [
        json!({"groupBys": []}),
        json!({"groupBys": [{"type": "log", "key": "body"}]}),
    ] {
        let body = json!({"query": query});
        let (status, _) = s.call(&auth, "POST", "logs/group_by/", body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    // All of them were written after the end of the other time.
    let before = json!({"date_from": "-2h", "date_to": "-1h"});
    let query = json!({"query": {"compareDateRange": before}});
    let compared = s.ok("POST", "logs/patterns/", query).await;
    assert_eq!(compared["baseline_total_count"], 0);
    assert_eq!(compared["patterns"][0]["baseline_count"], 0);

    let answer = s.ok("POST", "logs/patterns/", json!({"query": {}})).await;
    assert_eq!(answer["patterns"][0]["baseline_count"], Value::Null);
    assert_eq!(
        (&answer["total_count"], &answer["sampled"]),
        (&json!(6), &json!(false))
    );
    let first = &answer["patterns"][0];
    assert_eq!(
        (&first["pattern"], &first["count"]),
        (&json!("took <num> ms"), &json!(5))
    );
    assert_eq!(first["error_count"], 5);
    let regex = first["match_regex"].clone();
    assert_eq!(
        s.found(filter("log", "message", "regex", regex))
            .await
            .len(),
        5
    );
}

/// A short pattern can take a megabyte, and the rules are loaded with every batch.
#[tokio::test]
async fn rules_have_a_limit_for_memory() {
    let s = setup().await;
    let path = "logs/sampling_rules/";
    let auth = format!("Test {}", s.team.id);
    let large = |count: usize, enabled: bool| {
        json!({"name": "Large", "enabled": enabled, "rule_type": "path_drop",
            "config": {"patterns": vec![r"\w{20}"; count]}})
    };
    let groups = vec![json!({"key": "message", "operator": "regex", "value": r"\w{20}"}); 200];
    let groups = json!({"name": "Groups", "rule_type": "path_drop",
        "config": {"filter_group": {"type": "OR", "values": groups}}});
    for body in [large(1000, false), large(60, false), groups] {
        let (status, answer) = s.call(&auth, "POST", path, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    }
    let first = s.ok("POST", path, large(10, true)).await;
    // Rules that are off take nothing.
    let off = s.ok("POST", path, large(12, false)).await;
    let one = format!("{path}{}/", off["id"].as_str().unwrap());
    let on = json!({"enabled": true});
    let (status, _) = s.call(&auth, "PATCH", &one, on.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let first = format!("{path}{}/", first["id"].as_str().unwrap());
    s.ok("PATCH", &first, json!({"enabled": false})).await;
    s.ok("PATCH", &one, on).await;

    // As an older version stored it: both do not fit any more, and the first still works.
    let sql = "UPDATE logs_sampling_rules SET enabled = true, \
        priority = CASE WHEN name = 'Large' THEN 0 ELSE 1 END WHERE team_id = $1";
    let team = s.team.id;
    let postgres = &s.context.postgres;
    sqlx::query(sql).bind(team).execute(postgres).await.unwrap();
    let left_out = crate::rules_left_out(postgres, team).await.unwrap();
    assert_eq!(left_out.len(), 1);
    assert_eq!(left_out[0].1, LeftOut::NoMemory);
    let sent = vec![
        log(2, "info", "dropped", json!({"path": "a".repeat(30)})),
        log(1, "info", "stored", json!({"path": "/x"})),
    ];
    s.store("/i/v1/logs", logs("shop", sent)).await;
    assert_eq!(s.found(json!({})).await, ["stored"]);

    // A rule that does nothing could have kept what later ones drop.
    let sql = "UPDATE logs_sampling_rules SET config = '{\"patterns\": [\"(\"]}' \
        WHERE team_id = $1 AND id = (SELECT id FROM logs_sampling_rules \
        WHERE team_id = $1 ORDER BY priority, created_at, id LIMIT 1)";
    sqlx::query(sql).bind(team).execute(postgres).await.unwrap();
    let left_out = crate::rules_left_out(postgres, team).await.unwrap();
    let left_out: Vec<LeftOut> = left_out.iter().map(|one| one.1).collect();
    assert_eq!(left_out, [LeftOut::Unreadable, LeftOut::After]);
    let sent = vec![log(3, "info", "kept", json!({"path": "a".repeat(30)}))];
    s.store("/i/v1/logs", logs("shop", sent)).await;
    assert_eq!(s.found(json!({})).await.len(), 2);
}

#[tokio::test]
async fn rules_leave_out_logs_and_spans() {
    let s = setup().await;
    let path = "logs/sampling_rules/";
    let health = json!({"filter_group": {"type": "AND", "values": [{"type": "AND", "values": [
        {"key": "http.route", "type": "log_attribute", "operator": "exact", "value": ["/health"]}]}]}});
    let rule = json!({"name": "Health", "rule_type": "path_drop", "config": health});
    let off = s.ok("POST", path, rule).await;
    assert_eq!(
        (&off["enabled"], &off["priority"]),
        (&json!(false), &json!(0))
    );
    let levels = json!({"name": "Levels", "enabled": true, "rule_type": "severity_sampling",
        "config": {"actions": {"DEBUG": {"type": "drop"}}}});
    let levels = s.ok("POST", path, levels).await;
    assert_eq!(levels["priority"], 1);
    let send = async || {
        let sent = vec![
            log(3, "debug", "noise", json!({})),
            log(2, "error", "healthy", json!({"http.route": "/health"})),
            log(1, "error", "bad", json!({})),
        ];
        s.store("/i/v1/logs", logs("shop", sent)).await;
    };
    send().await;
    assert_eq!(s.found(json!({})).await, ["bad", "healthy"]);
    let one = format!("{path}{}/", off["id"].as_str().unwrap());
    s.ok("PATCH", &one, json!({"enabled": true})).await;
    // The first that fits decides, and that rule keeps errors.
    send().await;
    assert_eq!(s.found(json!({})).await.len(), 3);

    let spans = json!({"name": "Spans", "enabled": true, "source": "spans", "rule_type": "path_drop",
        "config": {"filter_group": {"type": "AND", "values": [
            {"key": "name", "type": "span_attribute", "operator": "exact", "value": "a"}]}}});
    s.ok("POST", path, spans).await;
    let body = json!([span(1, 0, "a", 0, 5), span(2, 1, "b", 0, 5)]);
    let body = json!({"resourceSpans": [{"scopeSpans": [{"spans": body}]}]});
    s.store("/i/v1/traces", body).await;
    assert_eq!(stored(&s).await.1, 1);

    // One of debug, and then one by the other rule, before which it comes.
    let rules = s.ok("GET", path, Value::Null).await;
    let dropped = |index: usize| rules["results"][index]["dropped_24h"].as_i64().unwrap();
    assert_eq!((dropped(0), dropped(1)), (1, 2));

    let order = json!({"ordered_ids": [levels["id"], off["id"]]});
    let page = s.ok("POST", &format!("{path}reorder/"), order).await;
    assert_eq!(page["results"][0]["name"], "Levels");
    let auth = format!("Test {}", s.team.id);
    let bad = [
        json!({"name": "x", "rule_type": "path_drop", "config": {"patterns": ["(["]}}),
        json!({"name": "", "rule_type": "path_drop"}),
        json!({"name": "x", "rule_type": "rate_limit"}),
        json!({"name": "x", "rule_type": "severity_sampling", "source": "spans"}),
    ];
    for body in bad {
        let (status, answer) = s.call(&auth, "POST", path, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    }
    s.call(&auth, "DELETE", &one, json!({})).await;
    let (status, _) = s.call(&auth, "GET", &one, json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_that_is_sent_again_is_stored_once() {
    let mut s = setup().await;
    let dir = tempfile::tempdir().unwrap();
    let config = || disk_log::Config::new(dir.path(), 100 << 20);
    s.context.log = Arc::new(DiskLog::open(config()).await.unwrap());
    // The same line twice in one upload is two lines.
    let mut line = log(1, "info", "same", json!({"n": 1}));
    line["timeUnixNano"] = (nanos(5).parse::<u64>().unwrap() | 1).to_string().into();
    let lines = logs("a", vec![line.clone(), line.clone()]).to_string();
    let spans = json!([span(1, 0, "a", 0, 5)]);
    let spans = json!({"resourceSpans": [{"scopeSpans": [{"spans": spans}]}]}).to_string();
    let send_both = async |s: &Setup| {
        for (path, body) in [("/i/v1/logs", &lines), ("/i/v1/traces", &spans)] {
            let status = send(&s.context, path, &s.team.api_token, body.clone()).await;
            assert_eq!(status, StatusCode::OK);
        }
    };
    send_both(&s).await;
    send_both(&s).await;
    drain(&s.context).await;
    assert_eq!(stored(&s).await, (2, 1, 2));
    // After a restart, and in a batch of its own.
    s.context.log = Arc::new(MemoryLog::default());
    s.context.log = Arc::new(DiskLog::open(config()).await.unwrap());
    send_both(&s).await;
    drain(&s.context).await;
    assert_eq!(stored(&s).await, (2, 1, 2));
    // Another project, and another upload.
    let status = send(&s.context, "/i/v1/logs", &s.other.api_token, lines.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let one = logs("a", vec![line]).to_string();
    send(&s.context, "/i/v1/logs", &s.team.api_token, one).await;
    drain(&s.context).await;
    assert_eq!(stored(&s).await.0, 3);
    let sql = format!("SELECT count() FROM logs WHERE team_id = {}", s.other.id);
    let rows = s.context.clickhouse.statement(sql).execute().await.unwrap();
    assert_eq!(&*rows, b"2\n");
}

/// After a power cut ClickHouse can have the rows of a batch and not its token. Another token
/// is the same for it.
#[tokio::test]
async fn a_batch_whose_token_is_forgotten_is_stored_once() {
    let s = setup().await;
    let token = &s.team.api_token;
    let mut ends = vec![];
    for n in 0..2 {
        let lines = [
            log(1, "info", "it's\n", json!({"n": n})),
            log(90_000, "info", "old", json!({})),
        ];
        let body = logs("a", lines.to_vec()).to_string();
        send(&s.context, "/i/v1/logs", token, body).await;
        let name = format!("a{n}");
        let spans = json!([span(1, 0, &name, 0, 5)]);
        let spans = json!({"resourceSpans": [{"scopeSpans": [{"spans": spans}]}]});
        send(&s.context, "/i/v1/traces", token, spans.to_string()).await;
        ends.push(s.context.log.bounds(STREAM).await.unwrap().end);
    }
    let store = async |end: u64, token: &str, is_again: bool| {
        let batch = s.context.log.read(STREAM, 0, Some(end), 1 << 20).await;
        let token = format!("{token}-{}", s.team.id);
        let mut buckets = Default::default();
        let done = consumer::process(
            &s.context,
            FAST,
            batch.unwrap(),
            end,
            (&token, is_again),
            &mut buckets,
        );
        done.await.unwrap();
        let (logs, spans, _) = stored(&s).await;
        (logs, spans)
    };
    assert_eq!(store(ends[0], "one", false).await, (2, 1));
    assert_eq!(store(ends[0], "two", true).await, (2, 1));
    // Only a part of the batch is there.
    assert_eq!(store(ends[1], "three", true).await, (4, 2));
    assert_eq!(store(ends[1], "four", true).await, (4, 2));
    // ClickHouse was killed when it had written the token, and not yet moved the rows to their
    // place. A deletion of rows leaves the tokens too.
    let delete = async |table: &str, which: &str| {
        let sql = format!(
            "ALTER TABLE {table} DELETE WHERE team_id = {} {which}",
            s.team.id
        );
        let sql = s.context.clickhouse.statement(sql);
        sql.setting("mutations_sync", 1).execute().await.unwrap();
    };
    assert_eq!(store(ends[1], "five", false).await, (8, 4));
    delete("logs", "").await;
    delete("trace_spans", "").await;
    assert_eq!(store(ends[1], "five", false).await, (0, 0), "remembered");
    assert_eq!(store(ends[1], "five", true).await, (4, 2));
    // The same for the insert of a rest, as often as it happens.
    for _ in 0..2 {
        delete("logs", "AND body = 'old'").await;
        assert_eq!(store(ends[1], "five", true).await, (4, 2));
    }
}

/// ClickHouse alone is killed or not there, and the app goes on.
#[tokio::test]
async fn a_second_try_of_the_same_process_looks_for_the_rows() {
    let s = setup().await;
    let body = logs("a", vec![log(1, "info", "x", json!({"n": 1}))]).to_string();
    send(&s.context, "/i/v1/logs", &s.team.api_token, body).await;
    let end = s.context.log.bounds(STREAM).await.unwrap().end;
    // The first try has got as far as this.
    let log = &s.context.log;
    log.register(STREAM, CONSUMER, Start::Oldest).await.unwrap();
    let token = log.prepare(STREAM, CONSUMER, end).await.unwrap();
    let batch = log.read(STREAM, 0, Some(end), 1 << 20).await.unwrap();
    let mut buckets = Default::default();
    let tried = (token.as_str(), false);
    consumer::process(&s.context, FAST, batch, end, tried, &mut buckets)
        .await
        .unwrap();
    let sql = format!("ALTER TABLE logs DELETE WHERE team_id = {}", s.team.id);
    let sql = s.context.clickhouse.statement(sql);
    sql.setting("mutations_sync", 1).execute().await.unwrap();
    assert_eq!(stored(&s).await.0, 0);
    drain(&s.context).await;
    assert_eq!(stored(&s).await.0, 1);
}

/// Nothing is said about what is there while an insert of the same batch still runs.
#[tokio::test]
async fn a_batch_waits_for_its_insert_that_still_runs() {
    let s = setup().await;
    let token = format!("slow-{}", s.team.id);
    let clickhouse = s.context.clickhouse.clone();
    let slow = clickhouse
        .statement(
            "INSERT INTO logs (team_id, uuid, timestamp, expires_at) SELECT 0, generateUUIDv4(), \
             now(), now() - sleepEachRow(1) FROM numbers(3) SETTINGS max_block_size = 1",
        )
        .setting("insert_deduplication_token", &token);
    let start = std::time::Instant::now();
    let wait = async {
        tokio::time::sleep(Duration::from_millis(700)).await;
        consumer::wait_for_insert(&s.context.clickhouse, &token)
            .await
            .unwrap();
        start.elapsed()
    };
    let (done, waited) = tokio::join!(slow.execute(), wait);
    done.unwrap();
    assert!(waited > Duration::from_secs(2), "{waited:?}");
}

/// The writer stops at each place where it waits, with a repeat in the same batch.
#[tokio::test(flavor = "multi_thread")]
async fn a_crash_does_not_take_an_upload_for_its_own_repeat() {
    for count in 0..30 {
        let mut s = setup().await;
        let dir = tempfile::tempdir().unwrap();
        let config = || disk_log::Config::new(dir.path(), 100 << 20);
        s.context.log = Arc::new(DiskLog::open(config()).await.unwrap());
        let body = logs("a", vec![log(1, "info", "x", json!({"n": 1}))]).to_string();
        for _ in 0..2 {
            send(&s.context, "/i/v1/logs", &s.team.api_token, body.clone()).await;
        }
        let end = s.context.log.bounds(STREAM).await.unwrap().end;
        tokio::select! {
            _ = poll_times(consumer::run(&s.context, FAST), count) => {}
            () = stored_up_to(&s.context, end) => {}
        }
        s.context.log = Arc::new(MemoryLog::default());
        s.context.log = Arc::new(DiskLog::open(config()).await.unwrap());
        send(&s.context, "/i/v1/logs", &s.team.api_token, body).await;
        drain(&s.context).await;
        assert_eq!(stored(&s).await, (1, 0, 1), "stopped after {count}");
    }
}

/// The server gives them their time, so nothing tells whether they are the same.
#[tokio::test]
async fn equal_lines_without_an_exact_time_are_all_kept() {
    let s = setup().await;
    for time in [
        Value::Null,
        format!("{}000000000", Utc::now().timestamp()).into(),
    ] {
        let mut line = log(1, "info", "tick", json!({}));
        line["timeUnixNano"] = time;
        for _ in 0..2 {
            s.store("/i/v1/logs", logs("a", vec![line.clone()])).await;
        }
    }
    assert_eq!(stored(&s).await.0, 4);
}

#[tokio::test]
async fn an_old_upload_is_no_repeat() {
    use crate::record::{Head, Signal};
    use crate::repeats::{Reader, find, id_of};
    let s = setup().await;
    let head = |hours_ago| Head {
        id: id_of(&s.team.api_token, Signal::Logs, 1, b"x"),
        is_by_content: true,
        token: s.team.api_token.clone(),
        signal: Signal::Logs,
        received_at: Utc::now() - chrono::TimeDelta::hours(hours_ago),
        max_age_days: 1,
        row_bytes: 1,
        body_bytes: 1,
    };
    let (old, new) = (head(7), head(0));
    let is_repeat = async |reader, offset, head| {
        let found = find(&s.context.postgres, reader, &[(offset, head)]).await;
        !found.unwrap().is_empty()
    };
    // Others can have removed it already, since this list is for all projects.
    assert!(!is_repeat(Reader::Store, 1, &old).await);
    assert!(!is_repeat(Reader::Store, 2, &new).await);
    assert!(!is_repeat(Reader::Store, 2, &new).await, "itself");
    assert!(is_repeat(Reader::Store, 3, &new).await);
    assert!(!is_repeat(Reader::Mirror, 3, &new).await);
}
