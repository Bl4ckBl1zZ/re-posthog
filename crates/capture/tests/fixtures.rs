//! Every recorded request to these endpoints gets PostHog's answer, and the stored
//! records mean the same as what PostHog published.

#![allow(clippy::unwrap_used, reason = "tests may panic")]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_capture::Settings;
use app_core::event::{CapturedEvent, LogRecord as _};
use app_core::log::{LogError, Stream};
use axum::body::Body;
use axum::http::Request;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use common::TestLog;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

/// Not satisfied, with the reason. These must fail: remove a line once it passes.
const DIFFERENT: [(&str, &str); 8] = [
    ("batch/quota-events", QUOTA),
    ("batch/quota-exceptions", QUOTA),
    ("i-v1-analytics-events/quota-events", QUOTA),
    ("i-v1-analytics-events/quota-exceptions", QUOTA),
    ("s/quota", QUOTA),
    ("batch/sink-reject", REFUSED),
    ("i-v1-analytics-events/sink-reject", REFUSED),
    (
        "i-v1-analytics-events/sink-retry",
        "a request is one append, so the event next to the one that failed is `retry` too",
    ),
];
const QUOTA: &str = "there are no quotas";
const REFUSED: &str = "the log has no permanent error except for the size";

/// Refuses some events by name, as the log behind the fixtures did.
fn refuse(stream: Stream, records: &[Bytes]) -> Option<LogError> {
    let names = records.iter().filter(|_| stream == Stream::Events);
    let mut names = names.map(|r| (r.len(), CapturedEvent::decode(r).unwrap().event));
    names.find_map(|(size, name)| match name.as_str() {
        "sink retry" => Some(LogError::Io(std::io::Error::other("busy"))),
        "sink too big" => {
            let max = size - 1;
            Some(LogError::TooLarge { size, max })
        }
        _ => None,
    })
}

fn fixtures() -> Vec<(String, Value)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sdk/http");
    let mut all = Vec::new();
    for folder in [
        "e",
        "i-v0-e",
        "batch",
        "capture",
        "track",
        "engage",
        "s",
        "i-v1-analytics-events",
    ] {
        let mut files: Vec<PathBuf> = std::fs::read_dir(root.join(folder))
            .unwrap()
            .map(|file| file.unwrap().path())
            .collect();
        files.sort();
        for file in files {
            let name = file.file_stem().unwrap().to_str().unwrap();
            // A decoded body can hold what serde_json refuses. It is not needed here.
            let text = std::fs::read_to_string(&file).unwrap();
            let mut fields: BTreeMap<String, Box<RawValue>> = serde_json::from_str(&text).unwrap();
            fields.remove("decoded_body");
            let parse = |raw: Box<RawValue>| serde_json::from_str::<Value>(raw.get()).unwrap();
            let fixture = fields.into_iter().map(|(key, raw)| (key, parse(raw)));
            all.push((format!("{folder}/{name}"), fixture.collect()));
        }
    }
    all
}

fn request(fixture: &Value) -> Request<Body> {
    let request = &fixture["request"];
    let mut query = form_urlencoded::Serializer::new(String::new());
    for pair in request["query"].as_array().unwrap() {
        query.append_pair(pair[0].as_str().unwrap(), pair[1].as_str().unwrap());
    }
    let query = query.finish();
    let path = request["path"].as_str().unwrap();
    let mut builder = Request::builder()
        .method(request["method"].as_str().unwrap())
        .uri(if query.is_empty() {
            path.to_owned()
        } else {
            format!("{path}?{query}")
        });
    for (name, value) in request["headers"].as_object().unwrap() {
        builder = builder.header(name, value.as_str().unwrap());
    }
    let body = request["body"].as_str().unwrap_or_default();
    let body = match request["body_encoding"].as_str().unwrap() {
        "base64" => STANDARD.decode(body).unwrap(),
        _ => body.as_bytes().to_vec(),
    };
    builder.body(Body::from(body)).unwrap()
}

/// Numbers of the fixtures that PostHog does not keep as they were sent: it reads JSON without
/// `float_roundtrip`, which can miss the last bit. We store what the SDK sent.
const ROUNDED: [(f64, f64); 4] = [
    (96.07, 96.070_000_000_000_01),
    (94.1, 94.100_000_000_000_01),
    (93.11, 93.110_000_000_000_01),
    (93.1, 93.100_000_000_000_01),
];

/// PostHog's tools rounded large numbers when they wrote the fixtures.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64(), b.as_f64());
            a == b
                || ROUNDED
                    .iter()
                    .any(|&(kept, sent)| (a, b) == (Some(kept), Some(sent)))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            let equal = |(key, value)| b.get(key).is_some_and(|other| same(value, other));
            a.len() == b.len() && a.iter().all(equal)
        }
        _ => a == b,
    }
}

fn time(value: &Value) -> Option<DateTime<Utc>> {
    value.as_str().map(|text| text.parse().unwrap())
}

/// What ingestion makes of PostHog's record before it does anything else.
fn expected_properties(event: &Value) -> Value {
    let data = &event["data"];
    let mut properties = data["properties"].as_object().unwrap().clone();
    for key in ["$set", "$set_once"] {
        if let Some(root) = data[key].as_object() {
            let mut merged = properties.get(key).and_then(Value::as_object).cloned();
            merged.get_or_insert_default().extend(root.clone());
            properties.insert(key.into(), Value::from(merged.unwrap()));
        }
    }
    let options = event["options"].as_object().cloned().unwrap_or_default();
    for (option, key) in [
        ("session_id", "$session_id"),
        ("window_id", "$window_id"),
        ("cookieless_mode", "$cookieless_mode"),
        ("disable_skew_correction", "$ignore_sent_at"),
        ("product_tour_id", "$product_tour_id"),
        ("process_person_profile", "$process_person_profile"),
    ] {
        if let Some(value) = options.get(option) {
            properties.insert(key.into(), value.clone());
        }
    }
    let empty = |properties: &Map<String, Value>, key| {
        properties
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .is_empty()
    };
    if let Some(name) = options.get("req_lib") {
        if empty(&properties, "$lib") {
            properties.insert("$lib".into(), name.clone());
            properties.insert("$lib_version".into(), options["req_lib_version"].clone());
        } else if properties["$lib"] == *name && empty(&properties, "$lib_version") {
            properties.insert("$lib_version".into(), options["req_lib_version"].clone());
        }
    }
    Value::from(properties)
}

/// Fields that differ, with both values.
fn differences(expected: &Value, stored: &Value) -> Vec<String> {
    let fields = expected.as_object().unwrap();
    let differ = fields
        .iter()
        .filter(|(key, value)| !same(value, &stored[*key]));
    differ
        .map(|(key, value)| format!("{key}: {value} but got {}", stored[key]))
        .collect()
}

/// The id and time in the form of the fixture, where that depends on the server.
fn placeholders(expected: &Value, uuid: uuid::Uuid, time: DateTime<Utc>) -> (Value, Value) {
    let made = expected["uuid"] == "<uuidv7>";
    let uuid = if made && uuid.get_version_num() == 7 {
        json!("<uuidv7>")
    } else {
        json!(uuid)
    };
    let written = expected["timestamp"].as_str().unwrap();
    let date = written.strip_prefix('<').map(|rest| &rest[..10]);
    let time = match date {
        Some(date) if date == time.format("%F").to_string() => json!(written),
        _ => json!(time),
    };
    (uuid, time)
}

async fn check(name: &str, fixture: &Value) -> Vec<String> {
    let forwarded = fixture["request"]["headers"]["x-forwarded-for"].as_str();
    let proxies = forwarded.map_or(0, |chain| chain.split(',').count());
    let log = Arc::new(TestLog::refusing(refuse));
    let context = common::context(log.clone(), proxies);
    let now = time(&fixture["server_time"]).unwrap();
    let settings = Settings {
        clock: Arc::new(move || now),
        ..Settings::default()
    };
    let response = common::send(&common::router(&context, settings), request(fixture)).await;

    let expected = &fixture["expected"];
    let mut problems = Vec::new();
    let mut headers = Map::new();
    for key in response.headers().keys() {
        let values = response.headers().get_all(key).iter();
        let values: Vec<_> = values.map(|value| value.to_str().unwrap()).collect();
        headers.insert(key.to_string(), json!(values.join(", ")));
    }
    let v1 = name.starts_with("i-v1");
    let status = response.status();
    if !v1 && fixture["request"]["method"] != "OPTIONS" {
        // Ours, so that browsers can read when to try again.
        let exposed = headers.remove("access-control-expose-headers");
        assert_eq!(exposed, Some(json!("retry-after")), "{name}");
    }
    if status == 503 && !v1 {
        assert_eq!(headers.remove("retry-after"), Some(json!("30")), "{name}");
    }
    headers.remove("content-length");
    let (status, body) = common::text(response).await;
    if expected["origin"] != "reference-executed" {
        assert_eq!(expected.as_object().unwrap().len(), 1, "{name}");
        return vec!["nothing to compare with".into()];
    }
    if expected["status"] != status.as_u16() {
        problems.push(format!("status {} but got {status}", expected["status"]));
    }
    if !same(&expected["headers"], &Value::from(headers.clone())) {
        problems.push(format!(
            "headers {} but got {headers:?}",
            expected["headers"]
        ));
    }
    let wanted = expected["body"].as_str().unwrap();
    // The end of this text was written by the tools behind the fixtures.
    let made_up = wanted.strip_suffix("refused by the oracle");
    if !made_up.map_or(wanted == body, |start| body.starts_with(start)) {
        problems.push(format!("body {wanted} but got {body}"));
    }

    let published = fixture["expected_events"].as_array().unwrap();
    let mut stored = Vec::new();
    if name.starts_with("s/") {
        for (replay, published) in common::replays(&*log).await.into_iter().zip(published) {
            let event = &published["event"];
            let properties = &event["data"]["properties"];
            let (uuid, _) = placeholders(event, replay.uuid, now);
            stored.push(differences(
                &json!({
                    "token": event["token"], "uuid": event["uuid"], "now": time(&event["now"]),
                    "distinct_id": event["distinct_id"], "sent_at": time(&event["sent_at"]),
                    "session_id": properties["$session_id"], "window_id": properties["$window_id"],
                    "source": properties["$snapshot_source"], "library": properties["$lib"],
                    "host": properties["$snapshot_host"], "items": properties["$snapshot_items"],
                }),
                &json!({
                    "token": replay.token, "uuid": uuid, "now": replay.received_at,
                    "distinct_id": replay.distinct_id, "sent_at": replay.sent_at,
                    "session_id": replay.session_id, "window_id": replay.window_id,
                    "source": replay.snapshot_source, "library": replay.library,
                    "host": replay.host, "items": replay.items,
                }),
            ));
        }
        assert!(common::events(&*log).await.is_empty());
    } else {
        for (record, published) in common::events(&*log).await.into_iter().zip(published) {
            let event = &published["event"];
            let (uuid, timestamp) = placeholders(event, record.uuid, record.timestamp);
            let written = event["timestamp"].as_str().unwrap();
            let expected_time = if written.starts_with('<') {
                event["timestamp"].clone()
            } else {
                json!(time(&event["timestamp"]))
            };
            let skip = published["headers"]["force_disable_person_processing"] == true;
            stored.push(differences(
                &json!({
                    "token": event["token"], "uuid": event["uuid"], "event": event["event"],
                    "distinct_id": event["distinct_id"], "timestamp": expected_time,
                    "now": time(&event["now"]), "sent_at": time(&event["sent_at"]),
                    "ip": event["ip"], "skip_person_processing": skip,
                    "historical": event["historical_migration"] == true,
                    "properties": expected_properties(event),
                }),
                &json!({
                    "token": record.token, "uuid": uuid, "event": record.event,
                    "distinct_id": record.distinct_id, "timestamp": timestamp,
                    "now": record.received_at, "sent_at": record.sent_at,
                    "ip": record.ip, "skip_person_processing": record.skip_person_processing,
                    "historical": record.historical_migration,
                    "properties": record.properties,
                }),
            ));
        }
    }
    let count = common::events(&*log).await.len() + common::replays(&*log).await.len();
    if count != published.len() {
        problems.push(format!("{} records but got {count}", published.len()));
    }
    problems.extend(stored.into_iter().flatten());
    problems
}

#[tokio::test]
async fn answers_and_records_are_those_of_posthog() {
    let all = fixtures();
    let mut failed = Vec::new();
    for (name, fixture) in &all {
        let problems = check(name, fixture).await;
        let known = DIFFERENT.iter().any(|(different, _)| different == name);
        if problems.is_empty() == known {
            failed.push(format!(
                "{name}: known {known}, {}",
                problems.join("\n    ")
            ));
        }
    }
    let passed = all.len() - failed.len() - DIFFERENT.len();
    println!(
        "{passed} of {} fixtures pass, {} are different by design",
        all.len(),
        DIFFERENT.len()
    );
    assert!(all.len() > 300, "the fixtures are gone");
    assert!(
        failed.is_empty(),
        "{} failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
}
