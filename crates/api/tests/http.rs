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
    assert_eq!(body["commit"], "unknown");
}

#[tokio::test]
async fn served_openapi_matches_the_generated_document() {
    let (status, body) = send("GET", "/api/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    let served: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(served, serde_json::to_value(app_api::openapi()).unwrap());
    assert!(served["paths"]["/_health"]["get"].is_object());
}

/// The server closes the connection then, and a proxy must not use it again.
#[tokio::test]
async fn answers_say_whether_the_connection_ends() {
    for (body, closes) in [("", false), ("some text", true)] {
        let request = Request::post("/api/nope").body(Body::from(body)).unwrap();
        let server = app_api::router(Some(context()));
        let response = server.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let header = response.headers().get("connection");
        assert_eq!(header.is_some_and(|value| value == "close"), closes);
    }
    let path = "/api/projects/1/tracing/views/a%00b";
    assert_eq!(send("GET", path).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn errors_are_not_kept() {
    let survey = format!("/external_surveys/{}", uuid::Uuid::nil());
    let media = format!("/uploaded_media/{}", uuid::Uuid::nil());
    for (method, path) in [
        ("GET", "/assets/index-0000.js"),
        ("HEAD", "/assets/index-0000.js"),
        ("GET", "/static/nope.js"),
        ("GET", "/static/1.2.3/nope.js"),
        ("GET", "/array/phc_nobody/config.js"),
        ("GET", "/array/phc_nobody/config"),
        ("GET", "/site_app/1/x/y/"),
        ("GET", media.as_str()),
        ("GET", survey.as_str()),
        ("GET", "/api/nope"),
        ("POST", "/nope"),
    ] {
        let request = Request::builder().method(method).uri(path);
        let request = request.body(Body::empty()).unwrap();
        let server = app_api::router(Some(context()));
        let response = server.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        let control = response.headers().get_all("cache-control");
        let control: Vec<_> = control.iter().collect();
        assert_eq!(control, ["no-store"], "{path}");
    }
}

#[tokio::test]
async fn api_and_sdk_paths_never_get_a_page() {
    for path in [
        "/api",
        "/api/nope",
        "/assets/nope",
        "/i/v9/e/",
        "/flags/?v=2",
        "/decide",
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
