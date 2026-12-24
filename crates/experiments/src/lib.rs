//! Experiments: which variant of a feature flag does better.
//!
//! An experiment has a flag that gives people their variants, and metrics. The queries
//! count what the people of each variant did ([`query`]), and [`statistics`] says how
//! certain a difference is.

mod change;
mod distributions;
mod health;
mod history;
mod holdouts;
mod http;
mod merge;
mod messages;
mod metric;
mod planning;
mod query;
mod record;
mod results;
mod shared_metrics;
pub mod statistics;
mod watching;

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

/// All HTTP endpoints of this module. Results come from the endpoint for queries.
pub fn routes() -> OpenApiRouter<Context> {
    results::register();
    http::routes()
}

/// Whether this metric gives results.
pub fn knows_metric(metric: &serde_json::Value) -> bool {
    metric::Metric::parse(metric).is_ok()
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![Arc::new(history::Daily), Arc::new(history::Fill)]
}

/// Background work, until `stop`.
pub async fn run(_context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    stop.cancelled().await;
    Ok(())
}
