use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler, NewJob};
use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use tokio_util::sync::CancellationToken;

use crate::metrics::{COUNTERS, add};
use crate::store::{self, IDS_PER_QUERY, Sessions};

pub fn retry(error: impl std::fmt::Display) -> JobError {
    JobError::Retry(error.to_string())
}

pub fn go_on(stop: &CancellationToken) -> Result<(), JobError> {
    if stop.is_cancelled() {
        return Err(retry("the server stops"));
    }
    Ok(())
}

const EXPIRY_LOCK: &str = "replay expiry";
const PLAYLIST_LOCK: &str = "replay playlists";

/// Either recordings of the team are being added to playlists, or some are being
/// deleted. Short, unlike the other lock, so that a deletion never waits for expiry.
pub async fn lock_playlists(
    transaction: &mut PgConnection,
    team: TeamId,
    to_delete: bool,
) -> sqlx::Result<()> {
    let lock = if to_delete {
        "SELECT pg_advisory_xact_lock(hashtextextended($1, $2))"
    } else {
        "SELECT pg_advisory_xact_lock_shared(hashtextextended($1, $2))"
    };
    let lock = sqlx::query(lock).bind(PLAYLIST_LOCK).bind(team);
    lock.execute(transaction).await?;
    Ok(())
}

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
        let payload: DeletePayload = serde_json::from_value(payload)
            .map_err(|_| JobError::Fatal("the payload is not a list of recordings".into()))?;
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
        let now = move_clock(context, Utc::now()).await.map_err(retry)?;
        expire(context, &stop, now, None).await
    }
}

/// All that is over, in all teams or only in some.
pub async fn expire(
    context: &Context,
    stop: &CancellationToken,
    now: DateTime<Utc>,
    only: Option<&[TeamId]>,
) -> Result<(), JobError> {
    let now = now.timestamp();
    let filter = only.map_or("", |_| "AND toString(team_id) IN {only:Array(String)}");
    let (mut team, mut session) = (TeamId(i64::MIN), String::new());
    loop {
        go_on(stop)?;
        // Whole recordings: blocks of one expire at different times.
        let mut expired = context.clickhouse.statement(format!(
            "SELECT team_id, session_id FROM replay_blocks \
                 WHERE (team_id, session_id) > ({{team:Int64}}, {{session:String}}) {filter} \
                 GROUP BY team_id, session_id \
                 HAVING max(expires_at) <= toDateTime({{now:Int64}}, 'UTC') \
                 ORDER BY team_id, session_id LIMIT {{limit:UInt64}}"
        ));
        if let Some(only) = only {
            expired = expired.param_array("only", only.iter().map(TeamId::to_string));
        }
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
    repeat_deletions(context, stop, only).await
}

/// How far expiry moves on in a run, of which there is one each hour.
const CLOCK_STEP: TimeDelta = TimeDelta::hours(6);

/// If the clock of the server jumps far ahead, everything seems to be over. So expiry
/// follows it slowly, which leaves days to notice. After a break, it catches up.
async fn move_clock(context: &Context, now: DateTime<Utc>) -> sqlx::Result<DateTime<Utc>> {
    let mut transaction = context.postgres.begin().await?;
    let insert = sqlx::query("INSERT INTO recording_storage DEFAULT VALUES ON CONFLICT DO NOTHING");
    insert.execute(&mut *transaction).await?;
    let clock = sqlx::query_scalar("SELECT expiry_clock FROM recording_storage FOR UPDATE");
    let clock = next_clock(clock.fetch_one(&mut *transaction).await?, now);
    sqlx::query("UPDATE recording_storage SET expiry_clock = $1")
        .bind(clock)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    if now - clock > TimeDelta::days(2) {
        let behind = (now - clock).num_hours();
        tracing::error!(
            behind,
            "the server was off for days, or its clock is wrong: recordings expire later"
        );
    }
    Ok(clock)
}

fn next_clock(clock: DateTime<Utc>, now: DateTime<Utc>) -> DateTime<Utc> {
    now.min(clock + CLOCK_STEP)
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
    store::remove_rows(context, team, &sessions, Some(now)).await?;
    transaction.commit().await?;
    add(&COUNTERS.recordings_expired, sessions.len());
    Ok(())
}

/// In case the job of a deletion failed too often.
async fn repeat_deletions(
    context: &Context,
    stop: &CancellationToken,
    only: Option<&[TeamId]>,
) -> Result<(), JobError> {
    let rows: Vec<(TeamId, String)> = sqlx::query_as(
        "SELECT team_id, session_id FROM recording_deletions \
             WHERE requested_at > now() - interval '3 days' \
             AND ($1::bigint[] IS NULL OR team_id = ANY($1))",
    )
    .bind(only)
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
            let removed = store::remove_rows(context, team, sessions, None);
            removed.await.map_err(retry)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_does_not_jump() {
        let start = DateTime::UNIX_EPOCH;
        let after = |hours| start + TimeDelta::hours(hours);
        assert_eq!(next_clock(start, after(1)), after(1));
        // A year ahead.
        assert_eq!(next_clock(start, after(9000)), after(6));
        // The clock was put right again.
        assert_eq!(next_clock(after(6), after(1)), after(1));
    }
}
