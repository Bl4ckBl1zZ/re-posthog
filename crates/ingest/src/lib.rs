//! Log consumers, deduplication, the ClickHouse writer and mirroring.

mod batch;
mod consumer;
mod cookieless;
mod definitions;
mod elements;
mod files;
mod geoip;
pub mod import;
mod json;
mod metrics;
mod mirror;
mod parked;
mod plan;
mod retry;
mod rows;
mod rules;
mod warnings;
mod window;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use app_core::context::Context;
use app_core::jobs::{JobError, JobHandler};
use async_trait::async_trait;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

pub use consumer::{Consumer, Options};
pub use geoip::MaxMind;
pub use metrics::{Lag, Metrics, Mirror, metrics};
pub use mirror::{MirrorOptions, StoredEvent, run as run_mirror, size_from};
pub use warnings::add_range;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new()
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![Arc::new(ForgetCookieless), Arc::new(ForgetUnreadable)]
}

/// Makes the ids of cookieless visitors anonymous when their day is over.
struct ForgetCookieless;

#[async_trait]
impl JobHandler for ForgetCookieless {
    fn kind(&self) -> &'static str {
        "ingest.forget_cookieless"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(60 * 60))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let done = cookieless::forget(&context.postgres, chrono::Utc::now()).await;
        done.map_err(|error| JobError::Retry(error.to_string()))
    }
}

/// Deletes records that could not be read after a while, because they can hold
/// personal data.
struct ForgetUnreadable;

const KEEP_UNREADABLE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

fn unreadable(context: &Context) -> PathBuf {
    context.config.data_dir.join("ingest/unreadable")
}

#[async_trait]
impl JobHandler for ForgetUnreadable {
    fn kind(&self) -> &'static str {
        "ingest.forget_unreadable"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(60 * 60))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let directory = unreadable(context);
        let work = move || delete_old(&directory, KEEP_UNREADABLE);
        let result = tokio::task::spawn_blocking(work).await;
        let result = result.unwrap_or_else(|error| Err(std::io::Error::other(error)));
        result.map_err(|error| JobError::Retry(error.to_string()))
    }
}

fn delete_old(directory: &Path, age: Duration) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(directory) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    for entry in entries {
        let entry = entry?;
        let written = entry.metadata()?.modified()?;
        // An error means that it is from the future.
        if written.elapsed().is_ok_and(|elapsed| elapsed > age) {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// Background work, until `stop`.
pub async fn run(context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    let ingest = async {
        Consumer::open(context.clone(), Options::default())
            .await
            .run()
            .await;
    };
    // The log gives each stream half of its space.
    let half = context.config.log_max_bytes / 2;
    let options = MirrorOptions {
        log_limits: Some((half, half)),
        ..MirrorOptions::default()
    };
    let mirror = run_mirror(context.clone(), options);
    // Stopping in the middle of a batch is like a crash, which is harmless.
    stop.run_until_cancelled(async { tokio::join!(ingest, mirror) })
        .await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_files_are_deleted() {
        let directory = tempfile::tempdir().unwrap();
        for (name, days) in [("old", 31), ("new", 29)] {
            let path = directory.path().join(name);
            std::fs::write(&path, name).unwrap();
            let time = std::time::SystemTime::now() - Duration::from_secs(days * 86_400);
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(time).unwrap();
        }
        delete_old(directory.path(), KEEP_UNREADABLE).unwrap();
        assert!(!directory.path().join("old").exists());
        assert!(directory.path().join("new").exists());
        delete_old(&directory.path().join("none"), KEEP_UNREADABLE).unwrap();
    }
}
