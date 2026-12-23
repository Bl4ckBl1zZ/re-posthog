//! The whole server with its log on disk, sending everything on to an old instance.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::io::Read as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_core::config::Config;
use axum::Router;
use axum::body::Bytes;
use axum::http::{StatusCode, Uri};
use reqwest::Client;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Stands for the old PostHog. It can be down.
#[derive(Clone, Default)]
struct Old {
    is_up: Arc<AtomicBool>,
    refused: Arc<AtomicBool>,
    /// Path and event.
    taken: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Old {
    async fn start(&self) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let old = self.clone();
        let router = Router::new().fallback(move |uri: Uri, body: Bytes| {
            let old = old.clone();
            async move { old.take(&uri, &body) }
        });
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        url
    }

    fn take(&self, uri: &Uri, body: &[u8]) -> (StatusCode, &'static str) {
        if !self.is_up.load(Ordering::SeqCst) {
            self.refused.store(true, Ordering::SeqCst);
            return (StatusCode::SERVICE_UNAVAILABLE, "");
        }
        let mut text = String::new();
        let mut reader = flate2::read::GzDecoder::new(body);
        reader.read_to_string(&mut text).unwrap();
        let body: Value = serde_json::from_str(&text).unwrap();
        let events = body.get("batch").unwrap_or(&body).as_array().unwrap();
        let events = events
            .iter()
            .map(|event| (uri.path().to_owned(), event.clone()));
        self.taken.lock().unwrap().extend(events);
        (StatusCode::OK, r#"{"status":"Ok"}"#)
    }

    fn at(&self, path: &str) -> Vec<Value> {
        let taken = self.taken.lock().unwrap();
        let taken = taken.iter().filter(|(at, _)| at.contains(path));
        taken.map(|(_, event)| event.clone()).collect()
    }
}

fn config(data: &std::path::Path, url: &str, old: &str) -> Config {
    Config::read(|name| match name {
        "PUBLIC_URL" => Some(url.into()),
        "DATA_DIR" | "LOG_NAME" => Some(data.to_str().unwrap().into()),
        "SECRET_KEY" => Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
        "SIGNUP_ENABLED" | "ALLOW_PRIVATE_NETWORK" => Some("true".into()),
        "MIRROR_URL" => Some(old.into()),
        "MIRROR_MARKER" => Some("test-1".into()),
        _ => std::env::var(name).ok(),
    })
    .unwrap()
}

async fn until<T>(what: &str, mut check: impl AsyncFnMut() -> Option<T>) -> T {
    for _ in 0..300 {
        if let Some(found) = check().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("{what} did not happen")
}

struct Server {
    url: String,
    stop: CancellationToken,
    task: JoinHandle<anyhow::Result<()>>,
}

impl Server {
    async fn start(data: &std::path::Path, old: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let stop = CancellationToken::new();
        let config = config(data, &url, old);
        let task = tokio::spawn(app_api::server::run(config, listener, stop.clone()));
        let http = Client::new();
        until("ready", async || {
            let answer = http.get(format!("{url}/_ready")).send().await.ok()?;
            answer.status().is_success().then_some(())
        })
        .await;
        Self { url, stop, task }
    }

    async fn stop(self) {
        self.stop.cancel();
        let ended = tokio::time::timeout(Duration::from_secs(30), self.task).await;
        ended.unwrap().unwrap().unwrap();
    }

    async fn sign_up(&self) -> String {
        // Or this person gets the id of the one that other tests expect.
        app_core::testing::seed(&app_core::testing::context()).await;
        let person = uuid::Uuid::new_v4().simple().to_string();
        let http = Client::new();
        let answer = http
            .post(format!("{}/api/signup/", self.url))
            .header("origin", &self.url)
            .json(&json!({
                "email": format!("{person}@example.com"),
                "password": "correct horse battery staple 42",
                "organization_name": person,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), 201);
        let cookies = answer.headers().get_all("set-cookie").iter();
        let cookies = cookies.map(|cookie| cookie.to_str().unwrap().split(';').next().unwrap());
        let cookie = cookies.collect::<Vec<_>>().join("; ");
        let request = http.get(format!("{}/api/projects/", self.url));
        let answer = request.header("cookie", cookie).send().await.unwrap();
        let projects: Value = answer.json().await.unwrap();
        projects["results"][0]["api_token"].as_str().unwrap().into()
    }

    async fn send(&self, token: &str, names: &[&str]) {
        let batch: Vec<Value> = names
            .iter()
            .map(|name| {
                json!({"event": name, "distinct_id": "ann", "uuid": uuid::Uuid::now_v7(),
                    "timestamp": "2026-11-01T10:00:00.123Z", "properties": {"$browser": "Firefox"}})
            })
            .collect();
        let request = Client::new().post(format!("{}/batch/", self.url));
        let request = request.json(&json!({"api_key": token, "batch": batch}));
        assert_eq!(request.send().await.unwrap().status(), 200);
    }

    async fn record(&self, token: &str, session: &str) {
        let now = std::time::SystemTime::now();
        let now = now
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let body = json!([{"event": "$snapshot", "properties": {
            "token": token, "distinct_id": "ann", "$session_id": session, "$window_id": session,
            "$snapshot_source": "web", "$snapshot_bytes": 100, "$snapshot_data":
            [{"type": 4, "timestamp": now, "data": {"href": "https://shop.example.com/",
              "width": 1280, "height": 720}}]}}]);
        let request = Client::new().post(format!("{}/s/", self.url)).json(&body);
        assert_eq!(request.send().await.unwrap().status(), 200);
    }
}

/// The old instance keeps prompts and answers for 30 days only. Here they stay.
#[tokio::test(flavor = "multi_thread")]
async fn prompts_and_answers_stay_here_and_reach_the_old_instance() {
    #[derive(serde::Deserialize)]
    struct Row {
        properties: String,
    }
    let data = tempfile::tempdir().unwrap();
    let old = Old::default();
    let old_url = old.start().await;
    old.is_up.store(true, Ordering::SeqCst);
    let server = Server::start(data.path(), &old_url).await;
    let token = server.sign_up().await;
    let id = uuid::Uuid::now_v7();
    let picture = format!(
        "data:image/png;base64,{}",
        "iVBORw0KGgoAAAAN".repeat(40_000)
    );
    let texts = json!({
        "$ai_input": [{"role": "user", "content": [{"type": "text", "text": "Hëllo 🦔"},
            {"type": "image_url", "image_url": {"url": picture}}]}],
        "$ai_output_choices": [{"role": "assistant", "content": "An answer"}],
        "$ai_tools": [{"name": "search"}],
    });
    let mut properties = texts.clone();
    properties["$ai_trace_id"] = json!("trace-1");
    let event = json!({"event": "$ai_generation", "distinct_id": "ann", "uuid": id,
        "timestamp": "2026-11-01T10:00:00.123Z", "properties": properties});
    let request = Client::new().post(format!("{}/batch/", server.url));
    let request = request.json(&json!({"api_key": token, "batch": [event]}));
    assert_eq!(request.send().await.unwrap().status(), 200);

    let there = until("the event at the old instance", async || {
        old.at("batch").pop()
    })
    .await;
    let config = config(data.path(), &server.url, &old_url);
    let clickhouse = app_core::clickhouse::ClickHouse::new(config.clickhouse).unwrap();
    let here = until("the event here", async || {
        let sql = "SELECT properties FROM events WHERE uuid = {id:UUID}";
        let rows = clickhouse
            .statement(sql)
            .param("id", id)
            .rows::<Row>()
            .await;
        rows.unwrap().pop()
    })
    .await;
    let here: Value = serde_json::from_str(&here.properties).unwrap();
    for (name, text) in texts.as_object().unwrap() {
        assert_eq!(&here[name], text, "{name}");
        assert_eq!(&there["properties"][name], text, "{name}");
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_reaches_the_old_instance_also_after_it_was_down() {
    let data = tempfile::tempdir().unwrap();
    let old = Old::default();
    let old_url = old.start().await;
    old.is_up.store(true, Ordering::SeqCst);

    let server = Server::start(data.path(), &old_url).await;
    let token = server.sign_up().await;
    let session = uuid::Uuid::now_v7().to_string();
    server.send(&token, &["one", "two"]).await;
    server.record(&token, &session).await;
    until("events at the old instance", async || {
        (old.at("batch").len() == 2 && old.at("/s").len() == 1).then_some(())
    })
    .await;
    let first = &old.at("batch")[0];
    assert_eq!(first["event"], "one");
    assert_eq!(first["distinct_id"], "ann");
    assert_eq!(first["properties"]["$mirrored_by"], "test-1");
    assert_eq!(first["properties"]["$browser"], "Firefox");
    assert_eq!(old.at("/s")[0]["properties"]["$session_id"], session);

    // The old instance goes down. Events are still accepted, and wait on the disk.
    old.is_up.store(false, Ordering::SeqCst);
    server.send(&token, &["three"]).await;
    until("a refused request", async || {
        old.refused.load(Ordering::SeqCst).then_some(())
    })
    .await;
    server.stop().await;
    let server = Server::start(data.path(), &old_url).await;
    server.send(&token, &["four", "five"]).await;
    assert_eq!(old.at("batch").len(), 2);

    old.is_up.store(true, Ordering::SeqCst);
    let events = until("the rest", async || {
        let events = old.at("batch");
        (events.len() >= 5).then_some(events)
    })
    .await;
    let mut names: BTreeMap<String, u32> = BTreeMap::new();
    for event in &events {
        *names
            .entry(event["event"].as_str().unwrap().into())
            .or_default() += 1;
    }
    let want = ["five", "four", "one", "three", "two"];
    assert_eq!(names, want.map(|name| (name.to_owned(), 1)).into());
    server.stop().await;
}
