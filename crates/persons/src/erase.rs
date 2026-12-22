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

use crate::work::detached_ids;
use crate::events::{Alone, MONTH, Month, Retry, TIMEOUT, parts, settle};

const PERSON_EVENTS: &str = "persons.delete_events";

/// Searches after a deletion, before the job is tried again later. Two are enough,
/// unless something else changes events at the same time.
const MAX_ROUNDS: usize = 10;

/// Which rows of `person_deletions`. They have the persons and their distinct ids, so
/// that no personal data stays in the finished job.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Request {
    pub(crate) team: TeamId,
    /// Later events belong to a person that came back.
    pub(crate) requested_at: DateTime<Utc>,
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
    let mut alone = Alone::wait(context, stop).await?;
    let persons: Vec<(Uuid, Vec<String>)> = sqlx::query_as(
        "SELECT person_uuid, distinct_ids FROM person_deletions
         WHERE team_id = $1 AND requested_at = $2 AND delete_events AND events_deleted_at IS NULL",
    )
    .bind(request.team)
    .bind(request.requested_at)
    .fetch_all(&context.postgres)
    .await?;
    if persons.is_empty() {
        return Ok(());
    }
    settle(context, stop).await?;
    let (uuids, ids): (Vec<_>, Vec<_>) = persons.into_iter().unzip();
    let ids = ids.concat();
    for _ in 0..MAX_ROUNDS {
        let found = find(context, &request, &uuids, &ids).await?;
        if found.is_empty() {
            sqlx::query(
                "UPDATE person_deletions SET events_deleted_at = now(), distinct_ids = '{}'
                 WHERE team_id = $1 AND requested_at = $2 AND delete_events",
            )
            .bind(request.team)
            .bind(request.requested_at)
            .execute(&context.postgres)
            .await?;
            return Ok(());
        }
        delete(context, &request, found, &mut alone, stop).await?;
    }
    Err("there are still events to delete".into())
}

async fn find(
    context: &Context,
    request: &Request,
    uuids: &[Uuid],
    ids: &[String],
) -> Result<Vec<Found>, Retry> {
    let (team, until) = (request.team, request.requested_at.timestamp_micros());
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
    let mut found: Vec<Found> = vec![];
    for part in parts(ids.to_vec(), |id| id) {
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
    .bind(uuids)
    .bind(request.requested_at)
    .fetch_all(&context.postgres)
    .await?
    .into_iter()
    .collect();
    found.retain(|found| !kept.contains(&found.person_id));

    // Events that have the person itself, but an id that it does not have any more.
    let own: HashSet<_> = ids.iter().collect();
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
    Ok(found)
}

async fn delete(
    context: &Context,
    request: &Request,
    found: Vec<Found>,
    alone: &mut Alone,
    stop: &CancellationToken,
) -> Result<(), Retry> {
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
                .param("team", request.team)
                .param("until", request.requested_at.timestamp_micros())
                .param_array("ids", part.iter().map(|(id, _)| id))
                .param_array("persons", part.iter().map(|(_, uuid)| uuid.to_string()));
            alone.check().await?;
            delete
                .setting("lightweight_deletes_sync", 1)
                .execute()
                .await?;
        }
    }
    Ok(())
}

/// Those of the ids that went to another person. Also if that one was deleted later:
/// then its own deletion says what happens to these events.
async fn moved_ids(
    context: &Context,
    team: TeamId,
    found: &[Found],
) -> Result<HashSet<String>, Retry> {
    let ids: HashSet<_> = found.iter().map(|found| found.distinct_id.clone()).collect();
    let ids: Vec<_> = ids.into_iter().collect();
    // Folding removes overrides, but not what Postgres knows.
    let mut moved = detached_ids(&context.postgres, team, &ids).await?;
    for part in parts(ids, |id| id) {
        let select = context.clickhouse.statement(
            "SELECT DISTINCT distinct_id FROM person_overrides
             WHERE team_id = {team:Int64} AND distinct_id IN {ids:Array(String)}",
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
    let mut alone = Alone::wait(context, stop).await?;
    settle(context, stop).await?;
    for events in waiting.chunk_by(|a, b| a.0 == b.0) {
        for part in events.chunks(1_000) {
            let team = part[0].0;
            let uuids: Vec<_> = part.iter().map(|(_, uuid)| *uuid).collect();
            delete_by_uuid(context, team, &uuids, &mut alone, stop).await?;
            sqlx::query(
                "UPDATE event_deletions SET events_deleted_at = now()
                 WHERE team_id = $1 AND event_uuid = ANY($2)",
            )
            .bind(team)
            .bind(uuids)
            .execute(&context.postgres)
            .await?;
        }
    }
    Ok(())
}

/// Until none of them is found.
async fn delete_by_uuid(
    context: &Context,
    team: TeamId,
    uuids: &[Uuid],
    alone: &mut Alone,
    stop: &CancellationToken,
) -> Result<(), Retry> {
    let uuids: Vec<_> = uuids.iter().map(Uuid::to_string).collect();
    for _ in 0..MAX_ROUNDS {
        let sql = format!(
            "SELECT DISTINCT {MONTH} AS month FROM events
             WHERE team_id = {{team:Int64}} AND uuid IN {{uuids:Array(UUID)}}"
        );
        let months = context.clickhouse.statement(sql).timeout(TIMEOUT);
        let months = months.param("team", team).param_array("uuids", &uuids);
        let months: Vec<HashMap<String, Month>> = months.rows().await?;
        if months.is_empty() {
            return Ok(());
        }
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
            alone.check().await?;
            delete
                .setting("lightweight_deletes_sync", 1)
                .execute()
                .await?;
        }
    }
    Err("there are still events to delete".into())
}

/// Removes deleted events, and the data of deleted persons, from the disk.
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
    let mut alone = Alone::wait(context, stop).await?;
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
        alone.check().await?;
        apply
            .setting("mutations_sync", 1)
            .execute()
            .await?;
    }
    purge_persons(context, &mut alone).await
}

/// A deleted person has a row that says so. The rows from before stay until ClickHouse
/// happens to merge them with it, which can take for ever.
async fn purge_persons(context: &Context, alone: &mut Alone) -> Result<(), Retry> {
    const OLD: &str = "is_deleted = 0 AND (team_id, id, version) IN (
        SELECT team_id, id, version FROM persons AS person
        INNER JOIN (SELECT team_id, id, max(version) AS deleted FROM persons
            WHERE is_deleted = 1 GROUP BY team_id, id) AS gone USING (team_id, id)
        WHERE person.version < gone.deleted)";
    let count = format!("SELECT toString(count()) AS rows FROM persons WHERE {OLD}");
    let count = context.clickhouse.statement(count).timeout(TIMEOUT);
    let count: Vec<HashMap<String, String>> = count.rows().await?;
    // A change reads the whole table, also if there is nothing to do.
    if count.iter().flat_map(HashMap::values).all(|rows| rows == "0") {
        return Ok(());
    }
    alone.check().await?;
    let remove = format!("ALTER TABLE persons DELETE WHERE {OLD}");
    let remove = context.clickhouse.statement(remove).timeout(TIMEOUT);
    remove
        .setting("mutations_sync", 1)
        .setting("allow_nondeterministic_mutations", 1)
        .execute()
        .await?;
    Ok(())
}
