//! Deletes events that someone asked to delete.
//!
//! Rows are marked first, which is cheap and hides them at once. A weekly job then
//! rewrites the parts that have marked rows, which removes them from the disk.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use app_core::context::Context;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler, NewJob};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::events::{MONTH, Month, Retry, TIMEOUT, parts, settle};

const PERSON_EVENTS: &str = "persons.delete_events";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Erased {
    pub(crate) uuid: Uuid,
    /// At the time of the deletion. Afterwards they can belong to someone else.
    pub(crate) distinct_ids: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Request {
    pub(crate) team: TeamId,
    /// Later events belong to a person that came back.
    pub(crate) requested_at: DateTime<Utc>,
    pub(crate) persons: Vec<Erased>,
}

pub(crate) fn job(request: &Request) -> serde_json::Result<NewJob> {
    let mut job = NewJob::new(PERSON_EVENTS, serde_json::to_value(request)?);
    // A deletion that someone asked for is never given up.
    job.max_attempts = i32::MAX as u32;
    Ok(job)
}

/// Events of deleted persons.
pub(crate) struct DeletePersonEvents;

#[async_trait]
impl JobHandler for DeletePersonEvents {
    fn kind(&self) -> &'static str {
        PERSON_EVENTS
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
        let request: Request = serde_json::from_value(payload)
            .map_err(|_| JobError::Fatal("the payload is not readable".into()))?;
        let done = delete_person_events(context, request, &stop).await;
        done.map_err(|error| error.0)
    }
}

/// Events with this distinct id and this person, as they are stored.
#[derive(Debug, Deserialize)]
struct Found {
    distinct_id: String,
    person_id: Uuid,
    month: Month,
}

pub(crate) async fn delete_person_events(
    context: &Context,
    request: Request,
    stop: &CancellationToken,
) -> Result<(), Retry> {
    settle(context, stop).await?;
    let (team, until) = (request.team, request.requested_at.timestamp_micros());
    let uuids: Vec<_> = request.persons.iter().map(|person| person.uuid).collect();
    let ids: Vec<String> = request
        .persons
        .into_iter()
        .flat_map(|person| person.distinct_ids)
        .collect();
    let own: HashSet<_> = ids.iter().cloned().collect();

    let mut found: Vec<Found> = vec![];
    let select = |condition: &str| {
        let sql = format!(
            "SELECT DISTINCT distinct_id, person_id, {MONTH} AS month FROM events
             WHERE team_id = {{team:Int64}} AND {condition}
                 AND timestamp <= fromUnixTimestamp64Micro({{until:Int64}})
                 AND created_at <= fromUnixTimestamp64Micro({{until:Int64}})"
        );
        let statement = context.clickhouse.statement(sql).timeout(TIMEOUT);
        let statement = statement.param("team", team).param("until", until);
        statement.setting("max_threads", 2)
    };
    for part in parts(ids, |id| id) {
        let select = select("distinct_id IN {ids:Array(String)}").param_array("ids", part);
        found.extend(select.rows::<Found>().await?);
    }
    // An id can have been deleted before, with a person whose events were to stay.
    let theirs: Vec<_> = found.iter().map(|found| found.person_id).collect();
    let kept: HashSet<Uuid> = sqlx::query_scalar(
        "SELECT person_uuid FROM person_deletions
         WHERE team_id = $1 AND person_uuid = ANY($2) AND person_uuid <> ALL($3)
             AND NOT delete_events AND requested_at < $4",
    )
    .bind(team)
    .bind(theirs)
    .bind(&uuids)
    .bind(request.requested_at)
    .fetch_all(&context.postgres)
    .await?
    .into_iter()
    .collect();
    found.retain(|found| !kept.contains(&found.person_id));

    // Events that have the person itself, but an id that it does not have any more.
    let mut others: Vec<Found> = vec![];
    for part in uuids.chunks(500) {
        let part = part.iter().map(Uuid::to_string);
        let select = select("person_id IN {persons:Array(UUID)}").param_array("persons", part);
        others.extend(select.rows::<Found>().await?);
    }
    others.retain(|found| !own.contains(&found.distinct_id));
    let moved = moved_ids(context, team, &others).await?;
    others.retain(|found| !moved.contains(&found.distinct_id));
    found.extend(others);

    let mut months: BTreeMap<Month, Vec<(String, Uuid)>> = BTreeMap::new();
    for found in found {
        let pairs = months.entry(found.month).or_default();
        pairs.push((found.distinct_id, found.person_id));
    }
    for (month, pairs) in months {
        for part in parts(pairs, |(id, _)| id) {
            if stop.is_cancelled() {
                return Err("stopped".into());
            }
            let sql = format!(
                "DELETE FROM events IN PARTITION {} WHERE team_id = {{team:Int64}}
                     AND distinct_id IN {{ids:Array(String)}}
                     AND (distinct_id, person_id)
                         IN arrayZip({{ids:Array(String)}}, {{persons:Array(UUID)}})
                     AND timestamp <= fromUnixTimestamp64Micro({{until:Int64}})
                     AND created_at <= fromUnixTimestamp64Micro({{until:Int64}})",
                month.0
            );
            let delete = context.clickhouse.statement(sql).timeout(TIMEOUT);
            let delete = delete
                .param("team", team)
                .param("until", until)
                .param_array("ids", part.iter().map(|(id, _)| id))
                .param_array("persons", part.iter().map(|(_, uuid)| uuid.to_string()));
            delete
                .setting("lightweight_deletes_sync", 1)
                .execute()
                .await?;
        }
    }
    sqlx::query(
        "UPDATE person_deletions SET events_deleted_at = now()
         WHERE team_id = $1 AND requested_at = $2 AND delete_events",
    )
    .bind(team)
    .bind(request.requested_at)
    .execute(&context.postgres)
    .await?;
    Ok(())
}

/// Those of the ids that belong to another person by now.
async fn moved_ids(
    context: &Context,
    team: TeamId,
    found: &[Found],
) -> Result<HashSet<String>, Retry> {
    let ids: HashSet<_> = found
        .iter()
        .map(|found| found.distinct_id.clone())
        .collect();
    let mut moved = HashSet::new();
    for part in parts(ids.into_iter().collect(), |id| id) {
        let select = context.clickhouse.statement(
            "SELECT distinct_id FROM person_overrides FINAL
             WHERE team_id = {team:Int64} AND distinct_id IN {ids:Array(String)}
                 AND is_deleted = 0",
        );
        let select = select.param("team", team).param_array("ids", part);
        let rows: Vec<HashMap<String, String>> = select.rows().await?;
        moved.extend(rows.into_iter().flat_map(HashMap::into_values));
    }
    Ok(moved)
}

/// Single events, from the table `event_deletions`.
pub(crate) struct DeleteEvents;

#[async_trait]
impl JobHandler for DeleteEvents {
    fn kind(&self) -> &'static str {
        "persons.delete_single_events"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(300))
    }

    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        delete_events(context, &stop).await.map_err(|error| error.0)
    }
}

pub(crate) async fn delete_events(
    context: &Context,
    stop: &CancellationToken,
) -> Result<(), Retry> {
    let waiting: Vec<(TeamId, Uuid)> = sqlx::query_as(
        "SELECT team_id, event_uuid FROM event_deletions WHERE events_deleted_at IS NULL
         ORDER BY team_id, event_uuid",
    )
    .fetch_all(&context.postgres)
    .await?;
    if waiting.is_empty() {
        return Ok(());
    }
    settle(context, stop).await?;
    for events in waiting.chunk_by(|a, b| a.0 == b.0) {
        for part in events.chunks(1_000) {
            let team = part[0].0;
            let uuids: Vec<_> = part.iter().map(|(_, uuid)| uuid.to_string()).collect();
            let sql = format!(
                "SELECT DISTINCT {MONTH} AS month FROM events
                 WHERE team_id = {{team:Int64}} AND uuid IN {{uuids:Array(UUID)}}"
            );
            let months = context.clickhouse.statement(sql).timeout(TIMEOUT);
            let months = months.param("team", team).param_array("uuids", &uuids);
            let months: Vec<HashMap<String, Month>> = months.rows().await?;
            for month in months.into_iter().flat_map(HashMap::into_values) {
                if stop.is_cancelled() {
                    return Err("stopped".into());
                }
                let sql = format!(
                    "DELETE FROM events IN PARTITION {} WHERE team_id = {{team:Int64}}
                         AND uuid IN {{uuids:Array(UUID)}}",
                    month.0
                );
                let delete = context.clickhouse.statement(sql).timeout(TIMEOUT);
                let delete = delete.param("team", team).param_array("uuids", &uuids);
                delete
                    .setting("lightweight_deletes_sync", 1)
                    .execute()
                    .await?;
            }
            sqlx::query(
                "UPDATE event_deletions SET events_deleted_at = now()
                 WHERE team_id = $1 AND event_uuid = ANY($2)",
            )
            .bind(team)
            .bind(part.iter().map(|(_, uuid)| *uuid).collect::<Vec<_>>())
            .execute(&context.postgres)
            .await?;
        }
    }
    Ok(())
}

/// Removes deleted events from the disk.
pub(crate) struct Purge;

#[async_trait]
impl JobHandler for Purge {
    fn kind(&self) -> &'static str {
        "persons.purge_deleted_events"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(7 * 86_400))
    }

    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        purge(context, &stop).await.map_err(|error| error.0)
    }
}

pub(crate) async fn purge(context: &Context, stop: &CancellationToken) -> Result<(), Retry> {
    let partitions = context.clickhouse.statement(
        "SELECT DISTINCT partition_id FROM system.parts
         WHERE database = currentDatabase() AND table = 'events' AND active
             AND has_lightweight_delete ORDER BY partition_id",
    );
    let partitions: Vec<HashMap<String, String>> = partitions.rows().await?;
    for partition in partitions.into_iter().flat_map(HashMap::into_values) {
        if stop.is_cancelled() {
            return Err("stopped".into());
        }
        let apply = context
            .clickhouse
            .statement("ALTER TABLE events APPLY DELETED MASK IN PARTITION ID {partition:String}");
        let apply = apply.param("partition", partition).timeout(TIMEOUT);
        apply.setting("mutations_sync", 1).execute().await?;
    }
    Ok(())
}
