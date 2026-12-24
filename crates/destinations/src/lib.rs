//! Sends events to other services, one by one or as files. See `docs/destinations.md`.

mod deliver;
pub mod events;
mod export;
mod export_http;
pub mod filters;
mod http;
mod internal;
mod mask;
mod reader;
mod store;
pub mod template;
pub mod templates;
#[cfg(test)]
mod tests;

pub use internal::is_internal;

use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    http::routes()
        .merge(export_http::routes())
        .layer(axum::middleware::from_fn(app_core::http::weigh_json))
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![
        Arc::new(deliver::Deliver),
        Arc::new(deliver::CleanUp),
        Arc::new(reader::Late),
        Arc::new(internal::InternalEvent),
        Arc::new(export::Schedule),
        Arc::new(export::Run),
    ]
}

/// Background work, until `stop`.
pub async fn run(context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    // Stopping in the middle of a batch is like a crash, which is harmless.
    stop.run_until_cancelled(reader::Reader::new(context).run())
        .await;
    Ok(())
}

/// Numbers since the start of the server.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, utoipa::ToSchema)]
pub struct Metrics {
    /// Deliveries that were made because an event matched.
    pub deliveries_created: u64,
    pub deliveries_sent: u64,
    /// Attempts, of which some are repeated.
    pub attempts_failed: u64,
    /// Problems of the reader, each of which is tried again.
    pub reader_errors: u64,
    pub exports_done: u64,
    pub export_attempts_failed: u64,
}

pub fn metrics() -> Metrics {
    Metrics {
        deliveries_created: reader::COUNTERS.matched.load(Relaxed),
        deliveries_sent: deliver::COUNTERS.sent.load(Relaxed),
        attempts_failed: deliver::COUNTERS.failed.load(Relaxed),
        reader_errors: reader::COUNTERS.errors.load(Relaxed),
        exports_done: export::COUNTERS.done.load(Relaxed),
        export_attempts_failed: export::COUNTERS.failed.load(Relaxed),
    }
}
