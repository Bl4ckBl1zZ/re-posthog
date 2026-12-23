#![allow(dead_code, reason = "each test file uses a part")]

mod log;

use std::net::SocketAddr;
use std::sync::Arc;

use app_capture::{Settings, routes_with};
use app_core::context::Context;
use app_core::event::{CapturedEvent, CapturedReplay, LogRecord};
use app_core::log::{DurableLog, Entry, Stream};
use app_core::testing;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, Response, StatusCode};
use axum::{Router, http};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpStream;
use tower::ServiceExt as _;
use uuid::Uuid;

pub use log::TestLog;

pub const TOKEN: &str = "phc_test";

/// A server with everything faked.
pub fn context(log: Arc<dyn DurableLog>, trusted_proxies: usize) -> Context {
    let mut context = testing::context();
    let mut config = (*context.config).clone();
    config.trusted_proxies = trusted_proxies;
    context.config = Arc::new(config);
    context.log = log;
    context
}

pub fn router(context: &Context, settings: Settings) -> Router {
    let router: Router<Context> = routes_with(settings).into();
    router.with_state(context.clone())
}

pub async fn send(router: &Router, mut request: Request<Body>) -> Response<Body> {
    let client: SocketAddr = "127.0.0.1:5000".parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(client));
    router.clone().oneshot(request).await.unwrap()
}

pub async fn text(response: Response<Body>) -> (StatusCode, String) {
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

pub fn post(path: &str, body: impl Into<Body>) -> Request<Body> {
    http::Request::post(path).body(body.into()).unwrap()
}

/// A valid request to capture v1.
pub fn post_v1(body: impl Into<Body>) -> Request<Body> {
    http::Request::post("/i/v1/analytics/events")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .header("user-agent", "test/1")
        .header("posthog-sdk-info", "posthog-node/6.13.3")
        .header("posthog-attempt", "1")
        .header("posthog-request-id", uuid::Uuid::nil().to_string())
        .header("posthog-request-timestamp", "2025-07-01T12:00:00Z")
        .body(body.into())
        .unwrap()
}

pub fn event(name: &str) -> String {
    format!(r#"{{"event":"{name}","distinct_id":"d","token":"{TOKEN}"}}"#)
}

async fn records<T: LogRecord>(log: &dyn DurableLog, stream: Stream) -> Vec<T> {
    let batch = log.read(stream, 0, None, usize::MAX).await.unwrap();
    let decode = |entry: &Entry| match entry {
        Entry::Record(record) => T::decode(&record.payload).unwrap(),
        Entry::Lost { .. } => panic!("lost"),
    };
    batch.entries.iter().map(decode).collect()
}

pub async fn events(log: &dyn DurableLog) -> Vec<CapturedEvent> {
    let mut events: Vec<CapturedEvent> = records(log, Stream::Events).await;
    events.retain(|event| event.event != CapturedEvent::REFUSED);
    events
}

/// Reason, name of the event and text of what the project is told.
#[allow(dead_code)]
pub async fn notices(log: &dyn DurableLog) -> Vec<[String; 3]> {
    let events: Vec<CapturedEvent> = records(log, Stream::Events).await;
    let events = events
        .iter()
        .filter(|one| one.event == CapturedEvent::REFUSED);
    let read = |event: &CapturedEvent| {
        assert_eq!(event.token, TOKEN);
        let properties: Value = serde_json::from_str(event.properties.get()).unwrap();
        ["reason", "event", "text"].map(|key| properties[key].as_str().unwrap().to_owned())
    };
    events.map(read).collect()
}

pub async fn replays(log: &dyn DurableLog) -> Vec<CapturedReplay> {
    records(log, Stream::Replay).await
}

pub fn recording(items: &str) -> String {
    format!(
        r#"[{{"event":"$snapshot","properties":{{"token":"{TOKEN}","distinct_id":"d","$session_id":"s","$snapshot_data":{items}}}}}]"#
    )
}

/// The body of a request to capture v1.
pub fn batch_v1(names: &[&str]) -> String {
    let events: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(n, name)| {
            json!({"event": name, "uuid": Uuid::from_u128(n as u128 + 1), "distinct_id": "d",
                   "timestamp": "2025-07-01T11:00:00Z"})
        })
        .collect();
    json!({"created_at": "2025-07-01T12:00:00Z", "batch": events}).to_string()
}

/// A real server.
pub async fn listen(router: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, service).await });
    address
}

/// A connection on which a request with this many bytes was started.
pub async fn connect(server: SocketAddr, path: &str, length: usize, start: &[u8]) -> TcpStream {
    let mut stream = open(server, path, length, "").await;
    stream.write_all(start).await.unwrap();
    stream
}

/// The same for capture v1 with a compressed body.
pub async fn connect_zstd(server: SocketAddr, length: usize) -> TcpStream {
    let encoding = "content-encoding: zstd\r\n";
    open(server, "/i/v1/analytics/events", length, encoding).await
}

async fn open(server: SocketAddr, path: &str, length: usize, more: &str) -> TcpStream {
    let mut stream = TcpStream::connect(server).await.unwrap();
    let info = "posthog-sdk-info: posthog-node/6.13.3\r\nposthog-attempt: 1\r\n\
        posthog-request-id: 0197c5a0-0000-7000-8000-000000000100\r\n\
        posthog-request-timestamp: 2025-07-01T12:00:00Z\r\nuser-agent: test/1\r\n";
    let head = format!(
        "POST {path} HTTP/1.1\r\nhost: test\r\nauthorization: Bearer {TOKEN}\r\n\
        content-type: application/json\r\n{info}{more}content-length: {length}\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream
}
