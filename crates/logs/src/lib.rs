//! Logs and traces from OpenTelemetry.
//!
//! [`intake`] checks an upload and puts it into the disk log as it is. [`consumer`] turns
//! uploads into rows, one insert per table for each batch, with the token of the batch: so
//! a crash neither loses nor repeats anything. The API answers in PostHog's shapes.

mod api;
mod consumer;
mod filters;
pub mod hogql;
pub mod import;
mod intake;
mod mirror;
mod otlp;
mod patterns;
mod record;
mod repeats;
mod rows;
mod sampling;
mod settings;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

pub use sampling::left_out as rules_left_out;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    intake::routes().merge(api::routes())
}

/// None: ClickHouse itself removes what has expired.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![]
}

/// Background work, until `stop`. It can stop anywhere, as in a crash.
pub async fn run(context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    tokio::select! {
        () = stop.cancelled() => {}
        () = consumer::run(&context, consumer::Settings::default()) => {}
        () = mirror::run(&context, mirror::Settings::default()) => {}
    }
    Ok(())
}
