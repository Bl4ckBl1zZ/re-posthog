//! Postgres-backed jobs and schedules.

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

/// Runs jobs and schedules with the handlers of all modules, until `stop`.
pub async fn run(
    _context: Context,
    _handlers: Vec<Arc<dyn JobHandler>>,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    stop.cancelled().await;
    Ok(())
}
