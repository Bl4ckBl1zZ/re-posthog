//! Surveys and their results. What SDKs read is in `app_flags::surveys`.

mod api;
mod change;
mod check;
mod hosted;
mod jobs;
mod pace;
mod record;
mod results;

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use utoipa_axum::router::OpenApiRouter;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    api::routes().merge(OpenApiRouter::from(hosted::routes()))
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![Arc::new(jobs::Upkeep)]
}
