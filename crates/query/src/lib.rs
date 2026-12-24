//! HogQL and insight queries.

use std::sync::Arc;
use std::time::Duration;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

mod actions;
pub mod dates;
mod editor;
pub mod engine;
mod events_query;
pub mod execute;
pub mod extra;
pub mod filters;
pub mod hogql;
mod http;
mod insights;
mod live;
mod newest;
mod queue;
mod selector;
mod sessions_query;
mod system;
mod traces;
mod usage;
mod web;
mod work;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    http::routes().merge(live::routes())
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![]
}

/// Background work, until `stop`.
pub async fn run(context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    let minute = Duration::from_secs(60);
    while let Some(()) = stop.run_until_cancelled(tokio::time::sleep(minute)).await {
        let save = context.query.save_usage();
        stop.run_until_cancelled(save).await;
    }
    context.query.stop();
    context.query.save_usage().await;
    Ok(())
}
