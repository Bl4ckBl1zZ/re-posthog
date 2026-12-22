//! Log consumers, deduplication, the ClickHouse writer and mirroring.

mod consumer;
mod cookieless;
mod definitions;
mod elements;
mod geoip;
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
pub use mirror::{MirrorOptions, run as run_mirror};

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new()
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![Arc::new(ForgetCookieless)]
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
    let mirror = run_mirror(context.clone(), MirrorOptions::default());
    // Stopping in the middle of a batch is like a crash, which is harmless.
    stop.run_until_cancelled(async { tokio::join!(ingest, mirror) })
        .await;
    Ok(())
}
