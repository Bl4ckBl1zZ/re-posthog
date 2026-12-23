//! AI observability. The events come in like all others and are in the events table;
//! this module adds what they cost, takes OpenTelemetry spans, and reads them as traces.
//! It also has the prompts of a project and the MCP server.

mod cost;
pub mod enrich;
pub mod mcp;
mod otel;
mod prices;
mod prompts;
mod references;
mod traces;

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

/// All HTTP endpoints of this module, except [`mcp::router`].
pub fn routes() -> OpenApiRouter<Context> {
    traces::routes()
        .merge(prompts::routes())
        .merge(otel::routes())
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
