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
use tower::ServiceExt as _;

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
    records(log, Stream::Events).await
}

pub async fn replays(log: &dyn DurableLog) -> Vec<CapturedReplay> {
    records(log, Stream::Replay).await
}
