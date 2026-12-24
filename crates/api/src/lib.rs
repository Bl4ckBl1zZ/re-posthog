//! HTTP server, OpenAPI document and the embedded web app.

use app_core::context::Context;
use axum::http::{HeaderValue, header};
use axum::response::Response;
use axum::{Extension, Json, Router, routing::get};
use connections::Shared;
use serde::Serialize;
use utoipa::{OpenApi, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

pub mod accounts;
mod addresses;
mod compat;
pub mod connections;
pub mod disk;
mod instance;
pub mod selftest;
pub mod server;
mod web;

#[derive(OpenApi)]
#[openapi(info(title = "Analytics API"))]
struct ApiDoc;

#[derive(Serialize, ToSchema)]
struct Health {
    /// Commit that the running server was built from, or `unknown`.
    commit: String,
    /// Version of the running server.
    version: &'static str,
    /// Changes when the embedded web app changes.
    web_version: &'static str,
}

/// Set by the image, so that another commit does not compile everything again.
pub fn commit() -> String {
    std::env::var("ANALYTICS_COMMIT").unwrap_or_else(|_| "unknown".into())
}

/// Reports that the process is up. Does not check the databases.
#[utoipa::path(get, path = "/_health", operation_id = "getHealth",
    responses((status = 200, body = Health)))]
async fn health() -> Json<Health> {
    Json(Health {
        commit: commit(),
        version: env!("CARGO_PKG_VERSION"),
        web_version: web::VERSION,
    })
}

fn base() -> OpenApiRouter {
    OpenApiRouter::with_openapi(ApiDoc::openapi()).routes(routes!(health))
}

fn modules() -> OpenApiRouter<Context> {
    OpenApiRouter::new()
        .merge(accounts::routes())
        .merge(instance::routes())
        .merge(app_alerts::routes())
        .merge(app_ai::routes())
        .merge(app_capture::routes())
        .merge(app_definitions::routes())
        .merge(app_deletion::routes())
        .merge(app_cohorts::routes())
        .merge(app_errors::routes())
        .merge(app_destinations::routes())
        .merge(app_experiments::routes())
        .merge(app_flags::routes())
        .merge(app_ingest::routes())
        .merge(app_jobs::routes())
        .merge(app_logs::routes())
        .merge(app_persons::routes())
        .merge(app_product::routes())
        .merge(app_query::routes())
        .merge(app_replay::routes())
        .merge(app_surveys::routes())
}

/// The API description the web client is generated from.
pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut doc = base().into_openapi();
    doc.merge(modules().into_openapi());
    doc
}

/// The whole server. Without a context it only has the health check and the web app.
pub fn router(context: Option<Context>) -> Router {
    let auth = context.as_ref().map(|context| context.auth.clone());
    let router = unguarded(context.clone());
    match (auth, context) {
        (Some(auth), Some(context)) => {
            let modules = modules().split_for_parts().0.with_state(context.clone());
            // Inside the guard, since the translations read bodies too.
            let router = compat::with(router, modules, Some(context));
            addresses::with_own_team(guarded(router), auth)
        }
        _ => guarded(router),
    }
}

/// Before anything reads a body: who sent it, how much there may be, and how long it may take.
fn guarded(router: Router) -> Router {
    router
        .layer(axum::middleware::from_fn(accounts::check_large))
        .layer(axum::middleware::from_fn(accounts::remember_peer))
        .layer(axum::middleware::from_fn(accounts::no_session_for_parts))
        .layer(axum::middleware::map_response(keep_no_errors))
}

/// What is missing or fails now can be there in a moment, as a file of the web app during an
/// update. Without a word about it, Cloudflare keeps a 404 for minutes.
async fn keep_no_errors(mut response: Response) -> Response {
    let status = response.status();
    if status.is_client_error() || status.is_server_error() {
        let value = HeaderValue::from_static("no-store");
        response.headers_mut().insert(header::CACHE_CONTROL, value);
    }
    response
}

/// Without the steps that name the caller's own team and translate addresses. A test reads its
/// list of routes, which nobody sees from outside those.
pub fn plain_router(context: Option<Context>) -> Router {
    guarded(unguarded(context))
}

fn unguarded(context: Option<Context>) -> Router {
    let mut router = base().split_for_parts().0.fallback(web::serve);
    if let Some(context) = context {
        let setup = app_ai::mcp::Setup {
            doc: serde_json::to_value(openapi()).unwrap_or_default(),
            secrets: context.secrets.clone(),
            answered: app_ai::mcp::Answered::Stored(context.postgres.clone()),
            site: accounts::site(&context.config.public_url),
        };
        let modules = modules().split_for_parts().0.with_state(context.clone());
        let tools = compat::with(modules.clone(), modules.clone(), Some(context));
        let mcp = app_ai::mcp::router(tools, setup);
        router = router.fallback_service(addresses::others(modules.clone()));
        router = router.merge(modules).merge(mcp);
    }
    // Once: it is large, and strangers can ask for it.
    let doc = axum::body::Bytes::from(openapi().to_json().unwrap_or_default());
    let kind = [(header::CONTENT_TYPE, "application/json")];
    router.route("/_health/", get(health)).route(
        "/api/openapi.json",
        get(move || async move { (Extension(Shared), kind, doc) }),
    )
}
