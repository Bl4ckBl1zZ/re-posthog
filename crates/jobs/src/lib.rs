//! Postgres-backed jobs and schedules.
//!
//! [`PgQueue`] adds jobs, a [`Worker`] runs them. A job runs at least once: a
//! worker holds it for a limited time (a lease) that it keeps extending, and
//! when it stops doing so the job goes to another worker.
//!
//! No two workers have the same job at a time, with one exception that cannot be fully
//! avoided: if the clock of the database jumps forward by more than a lease, another
//! process can take a job before its worker has renewed it.
//!
//! For authors of handlers: the text of a `JobError`, and of a panic, is kept in
//! `jobs.last_error` for a month and shown to instance admins. Never put customer data,
//! tokens or whole responses in it; name what failed, and ids.

use std::sync::{Arc, LazyLock};

use app_core::context::Context;
use app_core::jobs::JobHandler;
use tokio_util::sync::CancellationToken;

mod clean_up;
mod http;
mod metrics;
mod store;
#[cfg(test)]
mod tests;
mod worker;

pub use http::routes;
pub use metrics::{KindMetrics, Metrics};
pub use store::{JobState, PgQueue};
pub use worker::{SetupError, Worker, WorkerConfig};

static METRICS: LazyLock<Arc<Metrics>> = LazyLock::new(Arc::default);

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![Arc::new(clean_up::CleanUp)]
}

/// Runs jobs and schedules with the handlers of all modules, until `stop`. Then
/// ends within 4.5 seconds. Only fails if the handlers do not fit together.
pub async fn run(
    context: Context,
    handlers: Vec<Arc<dyn JobHandler>>,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    let config = WorkerConfig::default();
    let worker = Worker::new(context, handlers, config, METRICS.clone())?;
    worker.run(stop).await;
    Ok(())
}

/// The counters of [`run`].
pub fn metrics() -> &'static Metrics {
    &METRICS
}
