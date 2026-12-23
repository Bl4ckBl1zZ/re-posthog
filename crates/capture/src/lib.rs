//! SDK endpoints, body decoding and the on-disk log.

pub mod disk_log;

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use axum::extract::{Request, State};
use axum::middleware::from_fn;
use axum::routing::{MethodRouter, post};
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

mod ai;
mod arriving;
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
mod upload;
mod v0;
mod v1;

pub use arriving::{Arriving, Counted};
pub use http::{MIRRORED, cors, is_mirrored, token_problem};
pub use intake::Settings;
pub use upload::{Limits as UploadLimits, UploadError, Uploads};

/// All HTTP endpoints of this module.
///
/// What the server that serves them must set, as nothing here can:
///
/// - `into_make_service_with_connect_info::<SocketAddr>()`, or events have no address
///   if there is no proxy.
/// - `half_close(true)` for HTTP/1. Without it, hyper drops a request as soon as it
///   sees that the client has closed its side, often before the handler has read a body
///   that is complete. Browsers do that when a page is left. `axum::serve` cannot set
///   it; `hyper_util::server::conn::auto::Builder` can.
/// - `header_read_timeout` with a timer for HTTP/1, for clients that open a connection
///   and send no request. Bodies have their own limits, in [`Settings`].
pub fn routes() -> OpenApiRouter<Context> {
    routes_with(Settings::shared())
}

/// The same with other limits. The paths are not in the OpenAPI document, because
/// only SDKs use them.
pub fn routes_with(settings: Settings) -> OpenApiRouter<Context> {
    let intake = Arc::new(intake::Intake::new(settings));
    let mut events = OpenApiRouter::new();
    for (path, unwrap_twice, engage, large_ai) in [
        ("/e", true, false, false),
        ("/i/v0/e", false, false, false),
        ("/batch", false, false, false),
        ("/i/v0/ai/batch", false, false, true),
        ("/capture", true, false, false),
        ("/track", true, false, false),
        ("/engage", true, true, false),
    ] {
        let intake = Arc::clone(&intake);
        let kind = v0::Path {
            unwrap_twice,
            engage,
            large_ai,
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
    let events = both(events, "/s", methods);
    let handle = {
        let intake = Arc::clone(&intake);
        move |State(context): State<Context>, request: Request| {
            ai::handle(context, Arc::clone(&intake), request)
        }
    };
    let methods = post(handle).options(preflight);
    let events = both(events, "/i/v0/ai", methods).layer(http::cors(http::V0_METHODS));

    let handle = move |State(context): State<Context>, request: Request| {
        v1::handle(context, Arc::clone(&intake), request)
    };
    let v1 = both(
        OpenApiRouter::new(),
        "/i/v1/analytics/events",
        post(handle.clone()),
    );
    let v1 = both(v1, "/i/v1/ai/events", post(handle))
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
