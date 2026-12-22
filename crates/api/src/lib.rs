//! HTTP server, OpenAPI document and the embedded web app.

use axum::{Json, Router, routing::get};
use serde::Serialize;
use utoipa::{OpenApi, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

mod web;

#[derive(OpenApi)]
#[openapi(info(title = "Analytics API"))]
struct ApiDoc;

#[derive(Serialize, ToSchema)]
struct Health {
    /// Version of the running server.
    version: &'static str,
    /// Changes when the embedded web app changes.
    web_version: &'static str,
}

/// Reports that the process is up. Does not check the databases.
#[utoipa::path(get, path = "/_health", operation_id = "getHealth",
    responses((status = 200, body = Health)))]
async fn health() -> Json<Health> {
    Json(Health {
        version: env!("CARGO_PKG_VERSION"),
        web_version: web::VERSION,
    })
}

fn documented() -> OpenApiRouter {
    OpenApiRouter::with_openapi(ApiDoc::openapi()).routes(routes!(health))
}

/// The API description the web client is generated from.
pub fn openapi() -> utoipa::openapi::OpenApi {
    documented().into_openapi()
}

pub fn router() -> Router {
    let (router, doc) = documented().split_for_parts();
    router
        .route("/_health/", get(health))
        .route("/api/openapi.json", get(move || async { Json(doc) }))
        .fallback(web::serve)
}
