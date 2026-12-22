use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler, NewJob};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::metrics::{COUNTERS, add};
use crate::store::{self, FILE_PREFIX, IDS_PER_QUERY, Sessions};

fn retry(error: impl std::fmt::Display) -> JobError {
    JobError::Retry(error.to_string())
}

fn go_on(stop: &CancellationToken) -> Result<(), JobError> {
    if stop.is_cancelled() {
        return Err(retry("the server stops"));
    }
    Ok(())
}

const EXPIRY_LOCK: &str = "replay expiry";

/// Held while recordings of a team expire. Lasts until the transaction ends.
async fn lock_expiry(transaction: &mut PgConnection, team: TeamId) -> sqlx::Result<()> {
    let lock = sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, $2))");
    lock.bind(EXPIRY_LOCK)
        .bind(team)
        .execute(transaction)
        .await?;
    Ok(())
}

/// Keeps recordings of the team from expiring until the transaction ends, so that
/// nobody puts one in a playlist that is being removed. An error after 10 seconds.
pub async fn hold_expiry(transaction: &mut PgConnection, team: TeamId) -> Result<(), ApiError> {
    sqlx::query("SET LOCAL lock_timeout = '10s'")
        .execute(&mut *transaction)
        .await?;
    let lock = sqlx::query("SELECT pg_advisory_xact_lock_shared(hashtextextended($1, $2))");
    let locked = lock.bind(EXPIRY_LOCK).bind(team).execute(transaction).await;
    locked.map(|_| ()).map_err(|error| {
        let code = error.as_database_error().and_then(|error| error.code());
        if code.as_deref() == Some("55P03") {
            return ApiError::Unavailable("Old recordings are being deleted. Try again.".into());
        }
        error.into()
    })
}

/// Removes the rows of deleted recordings.
pub struct Delete;

#[derive(Serialize, Deserialize)]
struct DeletePayload {
    team_id: TeamId,
    session_ids: Vec<String>,
}

impl Delete {
    pub fn job(team_id: TeamId, session_ids: Vec<String>) -> NewJob {
        let payload = DeletePayload {
            team_id,
            session_ids,
        };
        NewJob::new("replay.delete", serde_json::json!(payload))
    }
}

#[async_trait]
impl JobHandler for Delete {
    fn kind(&self) -> &'static str {
        "replay.delete"
    }

    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let payload: DeletePayload =
            serde_json::from_value(payload).map_err(|error| JobError::Fatal(error.to_string()))?;
        let ids = payload.session_ids.into_iter().collect();
        let sessions = Sessions::from([(payload.team_id, ids)]);
        // Reads the list of deletions again: only those are ever removed.
        let removed = store::remove_deleted(context, &sessions).await;
        removed.map_err(retry)
    }
}

/// Removes the rows of recordings whose time is over and that are in no playlist.
pub struct Expire;

#[derive(Deserialize)]
struct SessionRow {
    team_id: TeamId,
    session_id: String,
}

#[async_trait]
impl JobHandler for Expire {
    fn kind(&self) -> &'static str {
        "replay.expire"
    }

    fn max_parallel(&self) -> usize {
        1
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(3600))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        let now = Utc::now().timestamp();
        let (mut team, mut session) = (TeamId(i64::MIN), String::new());
        loop {
            go_on(&stop)?;
            // Whole recordings: blocks of one expire at different times.
            let expired = context.clickhouse.statement(
                "SELECT team_id, session_id FROM replay_blocks \
                 WHERE (team_id, session_id) > ({team:Int64}, {session:String}) \
                 GROUP BY team_id, session_id \
                 HAVING max(expires_at) <= toDateTime({now:Int64}, 'UTC') \
                 ORDER BY team_id, session_id LIMIT {limit:UInt64}",
            );
            let expired = expired
                .param("team", team)
                .param("session", &session)
                .param("now", now)
                .param("limit", IDS_PER_QUERY)
                .setting("optimize_aggregation_in_order", 1)
                .timeout(Duration::from_secs(600));
            let expired: Vec<SessionRow> = expired.rows().await.map_err(retry)?;
            let count = expired.len();
            let mut teams: BTreeMap<TeamId, Vec<String>> = BTreeMap::new();
            for row in expired {
                (team, session) = (row.team_id, row.session_id.clone());
                teams.entry(row.team_id).or_default().push(row.session_id);
            }
            for (team, sessions) in teams {
                expire_recordings(context, team, sessions, now)
                    .await
                    .map_err(retry)?;
            }
            if count < IDS_PER_QUERY {
                break;
            }
        }
        self.repeat_deletions(context, &stop).await
    }
}

pub async fn expire_recordings(
    context: &Context,
    team: TeamId,
    mut sessions: Vec<String>,
    now: i64,
) -> anyhow::Result<()> {
    let mut transaction = context.postgres.begin().await?;
    lock_expiry(&mut transaction, team).await?;
    let kept: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT item.session_id FROM recording_playlist_items item \
         JOIN recording_playlists playlist ON playlist.id = item.playlist_id \
         WHERE playlist.team_id = $1 AND playlist.deleted_at IS NULL \
         AND item.session_id = ANY($2)",
    )
    .bind(team)
    .bind(&sessions)
    .fetch_all(&mut *transaction)
    .await?;
    let kept: HashSet<String> = kept.into_iter().collect();
    sessions.retain(|session| !kept.contains(session));
    // Only blocks that have expired. Another one may have arrived in between.
    store::remove_rows(&context.clickhouse, team, &sessions, Some(now)).await?;
    transaction.commit().await?;
    add(&COUNTERS.recordings_expired, sessions.len());
    Ok(())
}

impl Expire {
    /// In case the job of a deletion failed too often.
    async fn repeat_deletions(
        &self,
        context: &Context,
        stop: &CancellationToken,
    ) -> Result<(), JobError> {
        let rows: Vec<(TeamId, String)> = sqlx::query_as(
            "SELECT team_id, session_id FROM recording_deletions \
             WHERE requested_at > now() - interval '3 days'",
        )
        .fetch_all(&context.postgres)
        .await
        .map_err(retry)?;
        let mut teams: BTreeMap<TeamId, Vec<String>> = BTreeMap::new();
        for (team, session) in rows {
            teams.entry(team).or_default().push(session);
        }
        for (team, sessions) in teams {
            for sessions in sessions.chunks(IDS_PER_QUERY) {
                go_on(stop)?;
                let removed = store::remove_rows(&context.clickhouse, team, sessions, None);
                removed.await.map_err(retry)?;
            }
        }
        Ok(())
    }
}

/// Deletes files that no row refers to: those of removed recordings, and what
/// crashes left. A file stays as long as one of its blocks is in use.
pub struct CleanFiles;

const FILES_PER_QUERY: usize = 10_000;

/// Much longer than rows can take to appear after their file.
const MIN_FILE_AGE: Duration = Duration::from_secs(24 * 3600);

/// If there are no rows at all, this may be a new or damaged database next to old
/// files.
const MIN_FILE_AGE_WITHOUT_ROWS: Duration = Duration::from_secs(30 * 24 * 3600);

/// When a file was written, by its name. `None`: not one of ours, so it stays.
fn written_at(key: &str) -> Option<DateTime<Utc>> {
    let id = Uuid::parse_str(key.rsplit('/').next()?).ok()?;
    let (seconds, nanoseconds) = id.get_timestamp()?.to_unix();
    DateTime::from_timestamp(i64::try_from(seconds).ok()?, nanoseconds)
}

#[async_trait]
impl JobHandler for CleanFiles {
    fn kind(&self) -> &'static str {
        "replay.clean_files"
    }

    fn max_parallel(&self) -> usize {
        1
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(6 * 3600))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        clean_files(context, &stop, Utc::now()).await
    }
}

pub async fn clean_files(
    context: &Context,
    stop: &CancellationToken,
    now: DateTime<Utc>,
) -> Result<(), JobError> {
    #[derive(Deserialize)]
    struct Location {
        location: String,
    }
    let first = context
        .clickhouse
        .statement("SELECT location FROM replay_blocks LIMIT 1");
    let first: Vec<Location> = first.rows().await.map_err(retry)?;
    let min_age = if first.is_empty() {
        MIN_FILE_AGE_WITHOUT_ROWS
    } else {
        MIN_FILE_AGE
    };

    let mut after = String::new();
    loop {
        go_on(stop)?;
        // First the files, then the rows: old files never get new rows.
        let listed = context
            .blobs
            .list(FILE_PREFIX, &after, FILES_PER_QUERY)
            .await;
        let mut files = listed.map_err(retry)?;
        let count = files.len();
        let Some(last) = files.last() else {
            return Ok(());
        };
        after.clone_from(last);
        files.retain(|key| {
            let age = written_at(key).and_then(|written| (now - written).to_std().ok());
            age.is_some_and(|age| age >= min_age)
        });
        if let (Some(from), Some(to)) = (files.first(), files.last()) {
            // Rows that others replaced still count, until ClickHouse merges them away.
            let used = context.clickhouse.statement(
                "SELECT DISTINCT location FROM replay_blocks \
                 WHERE location >= {from:String} AND location <= {to:String}",
            );
            let used = used.param("from", from).param("to", to);
            let used: Vec<Location> = used
                .timeout(Duration::from_secs(600))
                .rows()
                .await
                .map_err(retry)?;
            let used: HashSet<String> = used.into_iter().map(|row| row.location).collect();
            for key in files.iter().filter(|key| !used.contains(*key)) {
                go_on(stop)?;
                context.blobs.delete(key).await.map_err(retry)?;
                add(&COUNTERS.files_deleted, 1);
            }
        }
        if count < FILES_PER_QUERY {
            return Ok(());
        }
    }
}
