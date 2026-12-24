//! Removes what is no longer needed.

use std::collections::HashSet;
use std::time::Duration;

use app_core::context::Context;
use app_core::jobs::{JobError, JobHandler};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::symbols::QUICK;

/// Files of source maps that nothing refers to, maps from the web that were not used for a
/// month, and code of frames that did not come for three. What was copied from PostHog stays.
pub struct Clean;

const PAGE: usize = 1000;
/// Time to finish an upload.
const UPLOAD: chrono::TimeDelta = chrono::TimeDelta::days(1);

#[async_trait]
impl JobHandler for Clean {
    fn kind(&self) -> &'static str {
        "errors.clean"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(24 * 60 * 60))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        let retry = |error: sqlx::Error| JobError::Retry(error.to_string());
        for sql in [
            "DELETE FROM error_symbol_sets \
             WHERE is_fetched AND last_used < now() - interval '30 days'",
            "DELETE FROM error_frames WHERE seen_at < now() - interval '90 days' AND NOT is_copied",
            "DELETE FROM error_attempts WHERE created_at < now() - interval '7 days'",
            "DELETE FROM error_spike_events WHERE detected_at < now() - interval '90 days'",
        ] {
            let done = sqlx::query(sql).execute(&context.postgres).await;
            done.map_err(retry)?;
        }
        let failed = |error: app_core::blob::BlobError| JobError::Retry(error.to_string());
        let mut after = String::new();
        while !stop.is_cancelled() {
            let keys = context.blobs.list("symbolsets/", &after, PAGE).await;
            let keys = keys.map_err(failed)?;
            let Some(last) = keys.last() else { break };
            after.clone_from(last);
            let old: Vec<&String> = keys.iter().filter(|key| is_old(file(key))).collect();
            let files: Vec<&str> = old.iter().map(|key| file(key)).collect();
            let used: Vec<String> = sqlx::query_scalar(
                "SELECT file_key FROM error_symbol_sets WHERE file_key = ANY($1)",
            )
            .bind(files)
            .fetch_all(&context.postgres)
            .await
            .map_err(retry)?;
            let used: HashSet<&str> = used.iter().map(String::as_str).collect();
            for key in old {
                if !used.contains(file(key)) {
                    context.blobs.delete(key).await.map_err(failed)?;
                }
            }
        }
        Ok(())
    }
}

/// The one that this belongs to.
fn file(key: &str) -> &str {
    key.strip_suffix(QUICK).unwrap_or(key)
}

/// Its name has the time when the upload was started.
fn is_old(key: &str) -> bool {
    let name = key.strip_prefix("symbolsets/").unwrap_or_default();
    let time = Uuid::parse_str(name).ok().and_then(|id| id.get_timestamp());
    let made = time.and_then(|time| DateTime::from_timestamp(time.to_unix().0 as i64, 0));
    made.is_some_and(|made| Utc::now() - made > UPLOAD)
}
