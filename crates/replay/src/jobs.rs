use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler, NewJob};
use app_core::log::{Consumer, LogError, Stream};
use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use tokio_util::sync::CancellationToken;

use crate::files::check_installation;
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
        let now = slow_clock(context, Utc::now()).await.map_err(retry)?;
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
    // If Postgres was lost, nobody knows which recordings are in playlists.
    check_installation(context).await.map_err(retry)?;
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

/// How far the slow clock goes on at once, and how often it does.
const CLOCK_STEP: TimeDelta = TimeDelta::hours(6);
const CLOCK_PAUSE: TimeDelta = TimeDelta::minutes(50);

/// If the clock of the server jumps far ahead, everything seems to be over. So the jobs
/// use one that follows it slowly, which leaves days to notice. After a break, it
/// catches up. It does not matter how often the jobs run or fail.
pub async fn slow_clock(context: &Context, now: DateTime<Utc>) -> sqlx::Result<DateTime<Utc>> {
    let mut transaction = context.postgres.begin().await?;
    let insert = sqlx::query("INSERT INTO recording_storage DEFAULT VALUES ON CONFLICT DO NOTHING");
    insert.execute(&mut *transaction).await?;
    let (clock, moved_at): (DateTime<Utc>, Option<DateTime<Utc>>) =
        sqlx::query_as("SELECT expiry_clock, clock_moved_at FROM recording_storage FOR UPDATE")
            .fetch_one(&mut *transaction)
            .await?;
    let next = next_clock(clock, moved_at, now);
    if let Some(next) = next {
        sqlx::query("UPDATE recording_storage SET expiry_clock = $1, clock_moved_at = $2")
            .bind(next)
            .bind(now)
            .execute(&mut *transaction)
            .await?;
    }
    transaction.commit().await?;
    let clock = next.unwrap_or(clock);
    if now - clock > TimeDelta::days(2) {
        let behind = (now - clock).num_hours();
        tracing::error!(
            behind,
            "the server was off for days, or its clock is wrong: recordings expire later"
        );
    }
    Ok(clock)
}

/// `None`: it stays, as it went on a moment ago.
fn next_clock(
    clock: DateTime<Utc>,
    moved_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    let since = moved_at.map(|moved_at| now - moved_at);
    if now >= clock && since.is_some_and(|since| (TimeDelta::zero()..CLOCK_PAUSE).contains(&since))
    {
        return None;
    }
    Some(now.min(clock + CLOCK_STEP))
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
    crate::api::forget_views(&mut transaction, team, &sessions).await?;
    transaction.commit().await?;
    add(&COUNTERS.recordings_expired, sessions.len());
    Ok(())
}

/// Removes all recordings of a team that is gone from Postgres, for the job that deletes
/// a project. Its data in the files is erased as that of other deleted recordings: from a
/// day later, at the latest after 7.
///
/// Call it after the team was deleted and forgotten by `context.teams`: then uploads that
/// still wait in the log are dropped, and this waits for those that are being stored. Can
/// be repeated after it failed, and must be until it works once.
pub async fn delete_team(
    context: &Context,
    stop: &CancellationToken,
    team: TeamId,
) -> Result<(), JobError> {
    let exists = "SELECT EXISTS (SELECT FROM teams WHERE id = $1)";
    let exists = sqlx::query_scalar(exists).bind(team);
    let exists: bool = exists.fetch_one(&context.postgres).await.map_err(retry)?;
    if exists {
        return Err(JobError::Fatal("the team still exists".into()));
    }
    let end = context.log.bounds(Stream::Replay).await.map_err(retry)?.end;
    let mut waits = 0;
    loop {
        go_on(stop)?;
        match context.log.position(Stream::Replay, Consumer::Ingest).await {
            Ok(position) if position.committed >= end => break,
            // Nothing was ever stored.
            Err(LogError::NotRegistered) => break,
            Ok(_) if waits < 60 => waits += 1,
            Ok(_) => return Err(retry("uploads are waiting to be stored")),
            Err(error) => return Err(retry(error)),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    loop {
        go_on(stop)?;
        let sessions = context.clickhouse.statement(
            "SELECT DISTINCT team_id, session_id FROM (\
             SELECT team_id, session_id FROM replay_blocks WHERE team_id = {team:Int64} \
             UNION ALL SELECT team_id, session_id FROM replay_console_logs \
             WHERE team_id = {team:Int64}) LIMIT {limit:UInt64}",
        );
        let sessions = sessions
            .param("team", team)
            .param("limit", IDS_PER_QUERY)
            .setting("output_format_json_quote_64bit_integers", 0)
            .timeout(Duration::from_secs(600));
        let sessions: Vec<SessionRow> = sessions.rows().await.map_err(retry)?;
        if sessions.is_empty() {
            break;
        }
        let ids: Vec<String> = sessions.into_iter().map(|row| row.session_id).collect();
        let removed = store::remove_rows(context, team, &ids, None);
        removed.await.map_err(retry)?;
    }
    // Nothing can bring them back any more.
    let forget = sqlx::query("DELETE FROM recording_deletions WHERE team_id = $1").bind(team);
    forget.execute(&context.postgres).await.map_err(retry)?;
    Ok(())
}

/// In case the job of a deletion failed too often, or ClickHouse was restored from a
/// backup that still has the recordings. So all deletions, however old.
async fn repeat_deletions(
    context: &Context,
    stop: &CancellationToken,
    only: Option<&[TeamId]>,
) -> Result<(), JobError> {
    let (mut team, mut session) = (TeamId(i64::MIN), String::new());
    loop {
        go_on(stop)?;
        let deleted: Vec<(TeamId, String)> = sqlx::query_as(
            "SELECT team_id, session_id FROM recording_deletions \
             WHERE (team_id, session_id) > ($1, $2) \
             AND ($3::bigint[] IS NULL OR team_id = ANY($3)) \
             ORDER BY team_id, session_id LIMIT $4",
        )
        .bind(team)
        .bind(&session)
        .bind(only)
        .bind(IDS_PER_QUERY as i64)
        .fetch_all(&context.postgres)
        .await
        .map_err(retry)?;
        let count = deleted.len();
        let Some(last) = deleted.last().cloned() else {
            return Ok(());
        };
        (team, session) = last;
        // One query for many teams, as there is mostly nothing.
        let teams: BTreeSet<String> = deleted.iter().map(|(team, _)| team.to_string()).collect();
        let sessions: BTreeSet<&String> = deleted.iter().map(|(_, session)| session).collect();
        let mut found = BTreeSet::new();
        for table in ["replay_blocks", "replay_console_logs"] {
            let rows = context.clickhouse.statement(format!(
                "SELECT DISTINCT team_id, session_id FROM {table} \
                 WHERE team_id IN arrayMap(id -> toInt64(id), {{teams:Array(String)}}) \
                 AND session_id IN {{sessions:Array(String)}}"
            ));
            let rows = rows
                .param_array("teams", &teams)
                .param_array("sessions", &sessions)
                .setting("output_format_json_quote_64bit_integers", 0)
                .timeout(Duration::from_secs(600));
            let rows: Vec<SessionRow> = rows.rows().await.map_err(retry)?;
            found.extend(rows.into_iter().map(|row| (row.team_id, row.session_id)));
        }
        let mut teams: BTreeMap<TeamId, Vec<String>> = BTreeMap::new();
        for (team, session) in deleted.into_iter().filter(|row| found.contains(row)) {
            teams.entry(team).or_default().push(session);
        }
        for (team, sessions) in teams {
            let removed = store::remove_rows(context, team, &sessions, None);
            removed.await.map_err(retry)?;
        }
        if count < IDS_PER_QUERY {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_does_not_jump() {
        let start = DateTime::UNIX_EPOCH;
        let after = |hours| start + TimeDelta::hours(hours);
        let next =
            |clock, moved_at, now| next_clock(after(clock), Some(after(moved_at)), after(now));
        assert_eq!(next(0, 0, 1), Some(after(1)));
        // A year ahead, and the job is tried again.
        assert_eq!(next(0, 0, 9000), Some(after(6)));
        assert_eq!(next(6, 9000, 9000), None);
        assert_eq!(next(6, 9000, 9001), Some(after(12)));
        // The clock was put right again.
        assert_eq!(next(6, 9000, 1), Some(after(1)));
        assert_eq!(next_clock(start, None, after(1)), Some(after(1)));
    }
}
