//! Deletes the recordings of persons that someone asked to delete with them.

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::jobs::{JobError, JobHandler, NewJob};
use async_trait::async_trait;
use chrono::TimeDelta;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::erase::Request;
use crate::events::{Retry, TIMEOUT, parts};

const KIND: &str = "persons.delete_recordings";

/// Until then, what was sent before the deletion is stored.
const LATER: TimeDelta = TimeDelta::minutes(30);

/// As in [`Request`], no personal data.
#[derive(Debug, Serialize, Deserialize)]
struct Payload {
    #[serde(flatten)]
    request: Request,
    /// Forgets the distinct ids after it.
    is_last: bool,
}

/// One looks now, and one again for recordings that were still on their way.
pub(crate) fn jobs(request: Request) -> serde_json::Result<[NewJob; 2]> {
    let job = |is_last: bool| -> serde_json::Result<NewJob> {
        let payload = serde_json::to_value(Payload { request, is_last })?;
        let mut job = NewJob::new(KIND, payload);
        // A deletion that someone asked for is never given up.
        job.max_attempts = i32::MAX as u32;
        job.run_at = is_last.then(|| request.requested_at + LATER);
        Ok(job)
    };
    Ok([job(false)?, job(true)?])
}

pub(crate) struct DeletePersonRecordings;

#[async_trait]
impl JobHandler for DeletePersonRecordings {
    fn kind(&self) -> &'static str {
        KIND
    }

    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        let payload: Payload = serde_json::from_value(payload)
            .map_err(|_| JobError::Fatal("the payload is not readable".into()))?;
        let done = delete(context, &payload, &stop).await;
        done.map_err(|error| error.0)
    }
}

async fn delete(
    context: &Context,
    payload: &Payload,
    stop: &CancellationToken,
) -> Result<(), Retry> {
    let request = payload.request;
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT unnest(distinct_ids) FROM person_deletions
         WHERE team_id = $1 AND requested_at = $2
             AND delete_recordings AND recordings_deleted_at IS NULL",
    )
    .bind(request.team)
    .bind(request.requested_at)
    .fetch_all(&context.postgres)
    .await?;
    for part in parts(ids, |id| id) {
        if stop.is_cancelled() {
            return Err("stopped".into());
        }
        // Whoever comes back with one of the ids has later recordings.
        let find = context.clickhouse.statement(
            "SELECT DISTINCT session_id FROM replay_blocks
             WHERE team_id = {team:Int64} AND distinct_id IN {ids:Array(String)}
                 AND is_deleted = 0
                 AND first_timestamp <= fromUnixTimestamp64Micro({until:Int64})",
        );
        let find = find.param("team", request.team).param_array("ids", part);
        let find = find.param("until", request.requested_at.timestamp_micros());
        let find = find.setting("max_threads", 2).timeout(TIMEOUT);
        #[derive(Deserialize)]
        struct Found {
            session_id: String,
        }
        let found: Vec<Found> = find.rows().await?;
        let found = found.into_iter().map(|found| found.session_id).collect();
        let deleted = app_replay::delete_recordings(context, request.team, found).await;
        deleted.map_err(|_: ApiError| Retry::from("the recordings could not be deleted"))?;
    }
    if payload.is_last {
        sqlx::query(
            "UPDATE person_deletions SET recordings_deleted_at = now(), distinct_ids = CASE
                 WHEN delete_events AND events_deleted_at IS NULL THEN distinct_ids
                 ELSE '{}' END
             WHERE team_id = $1 AND requested_at = $2 AND delete_recordings",
        )
        .bind(request.team)
        .bind(request.requested_at)
        .execute(&context.postgres)
        .await?;
    }
    Ok(())
}
