//! SDK endpoints, body decoding and the on-disk log.

pub mod disk_log;

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new()
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![]
}

/// Background work, until `stop`.
pub async fn run(_context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    stop.cancelled().await;
    Ok(())
}
