//! `/i/v0/ai` and larger AI events.
#![allow(clippy::unwrap_used, reason = "tests may panic")]

mod common;

use std::sync::Arc;

use app_capture::Settings;
use axum::Router;
use axum::http::{Request, StatusCode};
use common::{TOKEN, TestLog, batch_v1, events, notices, post, post_v1, send, text};
use serde_json::{Value, json};
use uuid::Uuid;

fn server(log: &Arc<TestLog>) -> Router {
    common::router(&common::context(log.clone(), 0), Settings::default())
}

fn form(parts: &[(&str, String)]) -> String {
    let part = |(name, text): &(&str, String)| {
        format!(
            "--b\r\ncontent-disposition: form-data; name=\"{name}\"\r\n\
             content-type: application/json\r\n\r\n{text}\r\n"
        )
    };
    parts.iter().map(part).collect::<String>() + "--b--\r\n"
}

fn event() -> Value {
    json!({"event": "$ai_generation", "distinct_id": "d",
        "uuid": "0197c5a0-0000-7000-8000-000000000001", "timestamp": "2025-07-01T11:00:00Z"})
}

async fn sent(server: &Router, token: &str, body: String) -> (StatusCode, String) {
    let request = Request::post("/i/v0/ai")
        .header("content-type", "multipart/form-data; boundary=b")
        .header("authorization", format!("Bearer {token}"));
    text(send(server, request.body(body.into()).unwrap()).await).await
}

#[tokio::test]
async fn an_event_in_parts() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    let long = "x".repeat(3_000_000);
    let properties = json!({"$ai_model": "m", "$ai_input": long}).to_string();
    let body = form(&[
        ("event", event().to_string()),
        ("event.properties", properties.clone()),
    ]);
    let (status, answer) = sent(&server, TOKEN, body).await;
    assert_eq!(status, 200, "{answer}");
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["accepted_parts"][1]["length"], properties.len());
    let stored = events(&*log).await;
    assert_eq!((stored.len(), &*stored[0].event), (1, "$ai_generation"));
    assert_eq!(stored[0].properties.get(), properties);
    assert_eq!(
        stored[0].timestamp.to_rfc3339(),
        "2025-07-01T11:00:00+00:00"
    );
}

#[tokio::test]
async fn wrong_forms() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    let with = |key: &str, value: Value| {
        let mut event = event();
        event["properties"] = json!({"$ai_model": "m"});
        event[key] = value;
        event.to_string()
    };
    let model = || ("event.properties", json!({"$ai_model": "m"}).to_string());
    for (parts, says) in [
        (vec![], "Missing required 'event'"),
        (vec![model()], "First part must be 'event'"),
        (vec![("event", "nope".into())], "JSON object"),
        (vec![("event", event().to_string())], "missing 'properties'"),
        (
            vec![("event", with("event", json!("$pageview")))],
            "must start with '$ai_'",
        ),
        (
            vec![("event", with("distinct_id", json!(" ")))],
            "distinct_id",
        ),
        (vec![("event", with("uuid", json!("x")))], "Invalid UUID"),
        (vec![("event", with("properties", json!({})))], "$ai_model"),
        (
            vec![("event", with("properties", json!({"$ai_model": ""})))],
            "$ai_model",
        ),
        (
            vec![("event", with("properties", json!({"$ai_model": ["m"]})))],
            "$ai_model",
        ),
        (
            [
                vec![("event", event().to_string())],
                std::iter::repeat_with(model).take(10).collect(),
            ]
            .concat(),
            "More than 10 parts",
        ),
        (
            vec![("event", with("x", json!(1))), model()],
            "both embedded properties",
        ),
        (
            vec![("event", event().to_string()), ("other", "1".into())],
            "Unknown multipart field",
        ),
    ] {
        let (status, answer) = sent(&server, TOKEN, form(&parts)).await;
        assert_eq!(status, 400, "{answer}");
        assert!(answer.contains(says), "{answer}");
    }
    let good = || form(&[("event", with("x", json!(1)))]);
    assert_eq!(sent(&server, "phx_personal", good()).await.0, 401);
    assert_eq!(sent(&server, "", good()).await.0, 401);
    let plain = post("/i/v0/ai", good());
    assert_eq!(send(&server, plain).await.status(), 401);
    let long = json!({"$ai_model": "m", "x": "x".repeat(13_000_000)}).to_string();
    let body = form(&[("event", event().to_string()), ("event.properties", long)]);
    assert_eq!(sent(&server, TOKEN, body).await.0, 413);
    assert!(events(&*log).await.is_empty());
}

#[tokio::test]
async fn large_ai_events_have_a_path_of_their_own() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    let batch = |name: &str| {
        let properties = json!({"$ai_model": "m", "x": "x".repeat(2_000_000)});
        let event = json!({"event": name, "distinct_id": "d", "properties": properties});
        json!({"api_key": TOKEN, "batch": [event]}).to_string()
    };
    for (path, name, status) in [
        ("/i/v0/ai/batch", "$ai_generation", 200),
        ("/i/v0/ai/batch/", "$pageview", 400),
        ("/batch", "$ai_generation", 413),
    ] {
        let answer = send(&server, post(path, batch(name))).await;
        assert_eq!(answer.status(), status, "{path} {name}");
    }
    assert_eq!(events(&*log).await.len(), 1);
}

#[tokio::test]
async fn new_sdks_have_another_path() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    for path in ["/i/v1/ai/events", "/i/v1/ai/events/"] {
        let mut request = post_v1(batch_v1(&["$ai_generation"]));
        *request.uri_mut() = path.parse().unwrap();
        assert_eq!(send(&server, request).await.status(), 200, "{path}");
    }
    assert_eq!(events(&*log).await[0].event, "$ai_generation");

    // Prompts can be long, other events not.
    let mut long: Value = batch_v1(&["$ai_generation", "$pageview"]).parse().unwrap();
    for event in long["batch"].as_array_mut().unwrap() {
        event["properties"] = json!({"$ai_input": "x".repeat(2_000_000)});
    }
    let (_, answer) = text(send(&server, post_v1(long.to_string())).await).await;
    let answer: Value = answer.parse().unwrap();
    let result = |n: usize| {
        let event = &long["batch"][n]["uuid"];
        answer["results"][event.as_str().unwrap()].clone()
    };
    assert_eq!(result(0)["result"], "ok", "{answer}");
    assert_eq!(result(1)["details"], "event_too_big", "{answer}");
}

/// The SDK gets an answer that nobody reads, so the project gets a warning as well.
#[tokio::test]
async fn what_is_refused_is_told() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    let told = async |request: Request<axum::body::Body>, status: u16| {
        let before = notices(&*log).await.len();
        let answer = send(&server, request).await;
        assert_eq!(answer.status().as_u16(), status);
        notices(&*log).await.split_off(before)
    };
    let big = |name: &str| {
        json!({"event": name, "distinct_id": "d", "uuid": Uuid::nil(),
        "timestamp": "2025-07-01T11:00:00Z", "properties": {"x": "x".repeat(2_000_000)}})
    };

    // New SDKs: a dropped event, one that is wrong, and a request that nobody can read.
    let mut batch: Value = batch_v1(&["$ai_generation"]).parse().unwrap();
    batch["batch"][0]["properties"]["x"] = "x".repeat(9_000_000).into();
    batch["batch"][0]["session_id"] = "x".repeat(200).into();
    assert!(told(post_v1(batch.to_string()), 200).await.is_empty());
    batch["batch"][0]["distinct_id"] = " ".into();
    let [notice] = &told(post_v1(batch.to_string()), 200).await[..] else {
        panic!("one notice")
    };
    assert_eq!(notice[..2], ["missing_distinct_id", "$ai_generation"]);
    let mut broken = post_v1("{");
    *broken.uri_mut() = "/i/v1/ai/events".parse().unwrap();
    let notice = &told(broken, 400).await[0];
    assert_eq!(notice[0], "ai_request_refused");

    // The older addresses
    let batch = json!({"api_key": TOKEN, "batch": [big("$ai_span"), big("$pageview")]});
    let two = told(post("/batch", batch.to_string()), 413).await;
    assert_eq!(two[0][..2], ["event_too_big", "$ai_span"]);
    assert_eq!(two[1][..2], ["event_too_big", "$pageview"]);
    let nobody = json!({"api_key": TOKEN, "batch": [{"event": "$ai_span"}]});
    let notice = &told(post("/i/v0/ai/batch", nobody.to_string()), 400).await[0];
    assert_eq!(notice[..2], ["ai_request_refused", "$ai_span"]);
    let form = form(&[("event", "{}".into())]);
    let request = Request::post("/i/v0/ai")
        .header("content-type", "multipart/form-data; boundary=b")
        .header("authorization", format!("Bearer {TOKEN}"));
    let notice = &told(request.body(form.into()).unwrap(), 400).await[0];
    assert_eq!(notice[0], "ai_request_refused");

    // Without a token there is nobody to tell.
    assert!(told(post("/i/v0/ai", "x"), 401).await.is_empty());
    assert!(events(&*log).await.len() == 1);
}
