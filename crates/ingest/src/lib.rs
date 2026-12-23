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
mod unreadable;
mod warnings;
mod window;

use std::sync::Arc;
use std::time::Duration;

use app_core::context::Context;
use app_core::jobs::{JobError, JobHandler};
use async_trait::async_trait;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

pub use consumer::{Consumer, Options};
pub use geoip::{MaxMind, names_in};
pub use metrics::{Lag, Metrics, Mirror, may_be_set_aside, metrics};
pub use mirror::{MirrorOptions, StoredEvent, run as run_mirror, size_from};
pub use parked::set_aside;
pub use unreadable::{Unreadable, unreadable};
pub use warnings::add_range;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new()
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![Arc::new(ForgetCookieless), Arc::new(unreadable::Forget)]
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
