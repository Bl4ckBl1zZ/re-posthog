//! Session recordings after capture: storage, index, reading and expiry.
//!
//! Capture writes each upload to the log. [`run`] stores them: the events in files,
//! and one row per upload in ClickHouse. The API reads both, and jobs remove what has
//! expired or was deleted. `store.rs` explains why no crash loses or repeats data, and
//! `files.rs` how data leaves the files, which matters for backups too.
//!
//! The tests need the lane's databases and an S3 store: `crates/replay/tools/s3.sh`.

mod api;
pub mod blob;
mod consumer;
mod files;
pub mod import;
mod jobs;
mod json;
mod metrics;
mod rrweb;
mod steps;
mod store;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use tokio_util::sync::CancellationToken;

pub use api::{delete_recordings, routes};
pub use jobs::delete_team;
pub use metrics::{Metrics, metrics};
pub use store::is_session_id;

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![
        Arc::new(jobs::Delete),
        Arc::new(jobs::Expire),
        Arc::new(files::Erase),
        Arc::new(files::Clean),
    ]
}

/// Background work, until `stop`. It can stop anywhere, as in a crash.
pub async fn run(context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    // Early, so that a second installation finds out before it can do harm.
    if let Err(error) = files::check_installation(&context).await {
        tracing::error!(%error, "cannot tell who owns the files of recordings");
    }
    tokio::select! {
        () = stop.cancelled() => {}
        () = consumer::run(&context, consumer::Settings::default()) => {}
    }
    Ok(())
}
