//! SDK endpoints, body decoding and the on-disk log.

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use axum::extract::{Request, State};
use axum::middleware::from_fn;
use axum::routing::{MethodRouter, post};
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

mod body;
mod fields;
mod http;
mod intake;
mod json;
mod lz64;
mod payload;
mod properties;
mod replay;
mod store;
mod timestamp;
mod v0;
mod v1;

pub use intake::Settings;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    routes_with(Settings::default())
}

/// The same with other limits. The paths are not in the OpenAPI document, because
/// only SDKs use them.
pub fn routes_with(settings: Settings) -> OpenApiRouter<Context> {
    let intake = Arc::new(intake::Intake::new(settings));
    let mut events = OpenApiRouter::new();
    for (path, unwrap_twice, engage) in [
        ("/e", true, false),
        ("/i/v0/e", false, false),
        ("/batch", false, false),
        ("/capture", true, false),
        ("/track", true, false),
        ("/engage", true, true),
    ] {
        let intake = Arc::clone(&intake);
        let kind = v0::Path {
            unwrap_twice,
            engage,
        };
        let handle = move |State(context): State<Context>, request: Request| {
            v0::handle(context, Arc::clone(&intake), kind, request)
        };
        let methods = post(handle.clone()).get(handle).options(preflight);
        events = both(events, path, methods);
    }
    let handle = {
        let intake = Arc::clone(&intake);
        move |State(context): State<Context>, request: Request| {
            replay::handle(context, Arc::clone(&intake), request)
        }
    };
    let methods = post(handle.clone()).get(handle).options(preflight);
    let events = both(events, "/s", methods).layer(http::cors(http::V0_METHODS));

    let handle = move |State(context): State<Context>, request: Request| {
        v1::handle(context, Arc::clone(&intake), request)
    };
    let v1 = both(OpenApiRouter::new(), "/i/v1/analytics/events", post(handle))
        .layer(from_fn(v1::echo_request_id))
        .layer(http::cors(http::V1_METHODS));
    events.merge(v1)
}

/// SDKs disagree on the slash, and do not follow redirects.
fn both(
    router: OpenApiRouter<Context>,
    path: &str,
    methods: MethodRouter<Context>,
) -> OpenApiRouter<Context> {
    router
        .route(path, methods.clone())
        .route(&format!("{path}/"), methods)
}

/// Only here for the `Allow` header: the CORS layer answers all these requests.
async fn preflight() {}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![]
}

/// Background work, until `stop`.
pub async fn run(_context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    stop.cancelled().await;
    Ok(())
}
