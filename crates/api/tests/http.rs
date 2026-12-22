// The exemption for tests does not reach helper functions in this file.
#![allow(clippy::unwrap_used)]

use app_core::testing::context;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use tower::ServiceExt as _;

async fn send(method: &str, path: &str) -> (StatusCode, Vec<u8>) {
    send_to(app_api::router(Some(context())), method, path).await
}

async fn send_to(server: axum::Router, method: &str, path: &str) -> (StatusCode, Vec<u8>) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("accept", "text/html,*/*;q=0.8")
        .body(Body::empty())
        .unwrap();
    let response = server.oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, body.to_vec())
}

#[tokio::test]
async fn health_reports_the_version() {
    let (status, body) = send("GET", "/_health").await;
    assert_eq!(status, StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
}

#[tokio::test]
async fn served_openapi_matches_the_generated_document() {
    let (status, body) = send("GET", "/api/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    let served: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(served, serde_json::to_value(app_api::openapi()).unwrap());
    assert!(served["paths"]["/_health"]["get"].is_object());
}

#[tokio::test]
async fn api_and_sdk_paths_never_get_a_page() {
    for path in [
        "/api",
        "/api/nope",
        "/assets/nope",
        "/e?data=abc",
        "/e/?data=abc",
        "/i/v9/e/",
        "/batch/",
        "/capture",
        "/flags/?v=2",
        "/decide",
        "/s/",
        "/array/phc_x/config",
        "/static/nope.js",
    ] {
        let bare = send_to(app_api::router(None), "GET", path).await;
        assert_eq!(bare.0, StatusCode::NOT_FOUND, "{path}");
        let page = send("GET", path).await.1;
        assert!(!page.trim_ascii_start().starts_with(b"<"), "{path}");
    }
    assert_eq!(send("POST", "/nope").await.0, StatusCode::NOT_FOUND);
    assert_eq!(send("GET", "/_health/").await.0, StatusCode::OK);
}
