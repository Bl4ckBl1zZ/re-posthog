//! Every change of a job's state, one statement each.
//!
//! `attempt` grows with every claim and never goes back, so a claim is known by
//! `(id, attempt)`: a worker that lost its job matches no row. All times come
//! from the database, so the clocks of the workers do not matter.
//!
//! Jobs with the same kind and unique key: the index allows one `ready` job, and
//! `claim` leaves it alone while another is `running`. So they never run together.
//! A running job is cancelled by marking it; it stays `running` until its worker
//! has stopped it, or its key would be free too early.

use std::time::{Duration, Instant};

use app_core::error::ApiError;
use app_core::jobs::{JobQueue, NewJob};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::postgres::types::PgInterval;
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;

/// Attempts that a retry by hand allows. Also the default of [`NewJob`].
const ATTEMPTS: i32 = 10;
const BATCH: i64 = 1000;
/// Unique key of scheduled jobs, so that a slow one does not overlap or pile up.
const SCHEDULE_KEY: &str = "schedule";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, sqlx::Type, ToSchema)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum JobState {
    /// Waiting for its time, a free worker, or the next attempt.
    Ready,
    Running,
    Done,
    /// Gave up, or was cancelled.
    Failed,
}

/// Sends the payload to the workers when the transaction commits. The channel
/// has the schema in its name because channels are shared by a whole database.
macro_rules! notify {
    ($payload:literal) => {
        concat!("pg_notify('jobs.' || current_schema(), '", $payload, "')")
    };
}

/// `last_error` of a cancelled job. In a running one, it tells the worker to stop.
macro_rules! cancelled {
    () => {
        "'Cancelled.'"
    };
}

/// True if a job with the same key as `$job` is in the state.
macro_rules! same_key {
    ($job:literal, $state:literal) => {
        concat!(
            "EXISTS (SELECT FROM jobs AS other WHERE other.state = '",
            $state,
            "' AND other.kind = ",
            $job,
            ".kind AND other.unique_key = ",
            $job,
            ".unique_key)"
        )
    };
}

/// What happens to a job if one with its key waits already.
///
/// The lock matters: without it a worker could run the waiting job before the data of
/// this transaction can be seen. Each trigger has all its attempts, however many the
/// job has used, limited to what an integer can hold.
macro_rules! if_one_waits {
    () => {
        "ON CONFLICT (kind, unique_key) WHERE state = 'ready'
             DO UPDATE SET run_at = least(jobs.run_at, excluded.run_at),
                 max_attempts = greatest(jobs.max_attempts, excluded.max_attempts
                     + least(jobs.attempt, 2147483647 - excluded.max_attempts))"
    };
}

/// Ends the attempts of the running jobs that `$old` selects and locks.
///
/// `$1` and `$2` are the shortest and the longest delay, `$3` how it ended (`done`,
/// `failed`, `retry` or `release`) and `$4` the error. Scheduled kinds wait at most
/// one interval, or a long delay would hold up the runs after it.
macro_rules! end_attempts {
    ($old:literal) => {
        concat!(
            "WITH old AS MATERIALIZED (",
            $old,
            "),
             ending AS (
                 SELECT id, CASE
                     WHEN $3 = 'done' THEN 'done'
                     WHEN $3 = 'failed' OR last_error = ",
            cancelled!(),
            " OR ($3 = 'retry' AND attempt >= max_attempts) THEN 'failed'
                     -- The one that waits does the same work.
                     WHEN ",
            same_key!("old", "ready"),
            " THEN 'left'
                     ELSE 'ready' END AS state, kind, unique_key
                 FROM old),
             -- That one may be due much later than a retry would be.
             sooner AS (
                 UPDATE jobs SET run_at = least(jobs.run_at,
                     now() + CASE WHEN $3 = 'release' THEN interval '0' ELSE $1 END)
                 FROM ending WHERE ending.state = 'left' AND jobs.state = 'ready'
                     AND jobs.kind = ending.kind AND jobs.unique_key = ending.unique_key),
             ended AS (
                 UPDATE jobs SET
                     state = CASE ending.state WHEN 'left' THEN 'failed' ELSE ending.state END,
                     locked_until = NULL,
                     finished_at = CASE WHEN ending.state <> 'ready' THEN now() END,
                     last_error = CASE
                         WHEN $3 = 'done' THEN nullif(last_error, ",
            cancelled!(),
            ")
                         WHEN last_error = ",
            cancelled!(),
            " THEN last_error
                         ELSE coalesce($4, last_error, CASE WHEN ending.state = 'left'
                             THEN 'Left to the next job with this key.' END) END,
                     -- Instead of a lower `attempt`, which must not repeat.
                     max_attempts = CASE WHEN $3 = 'release'
                         THEN least(max_attempts, 2147483646) + 1 ELSE max_attempts END,
                     run_at = CASE
                         WHEN ending.state <> 'ready' THEN run_at
                         WHEN $3 = 'release' THEN now()
                         ELSE now() + (0.5 + random() / 2) * least(
                             $2, $1 * power(2, least(attempt - 1, 30)),
                             (SELECT every FROM schedules WHERE name = jobs.kind)) END
                 FROM ending WHERE jobs.id = ending.id
                 RETURNING jobs.unique_key, jobs.state)
             SELECT state,
                 -- With a key, another job may have waited for this one.
                 CASE WHEN state = 'ready' OR unique_key IS NOT NULL THEN ",
            notify!("wake"),
            " END
             FROM ended"
        )
    };
}

pub(crate) fn interval(duration: Duration) -> PgInterval {
    PgInterval {
        months: 0,
        days: 0,
        microseconds: i64::try_from(duration.as_micros()).unwrap_or(i64::MAX),
    }
}

/// Adds jobs to the table that [`Worker`](crate::Worker) reads.
#[derive(Clone)]
pub struct PgQueue(pub PgPool);

#[async_trait]
impl JobQueue for PgQueue {
    async fn enqueue(&self, job: NewJob) -> Result<(), ApiError> {
        let mut connection = self.0.acquire().await?;
        self.enqueue_in(&mut connection, job).await
    }

    /// Also locks a waiting job with the same key until the transaction ends, or
    /// waits for the transaction that has. So transactions that add several keys
    /// must do it in the same order, or they can deadlock.
    async fn enqueue_in(
        &self,
        transaction: &mut PgConnection,
        job: NewJob,
    ) -> Result<(), ApiError> {
        if job.max_attempts == 0 {
            return Err(ApiError::invalid("max_attempts", "Must be at least 1."));
        }
        sqlx::query(concat!(
            "WITH added AS (
                 INSERT INTO jobs (kind, payload, unique_key, run_at, max_attempts)
                 VALUES ($1, $2, $3, coalesce($4, now()), $5)
                 ",
            if_one_waits!(),
            "
                 RETURNING id)
             SELECT ",
            notify!("wake"),
            " FROM added"
        ))
        .bind(job.kind)
        .bind(job.payload)
        .bind(job.unique_key)
        .bind(job.run_at)
        .bind(i32::try_from(job.max_attempts).unwrap_or(i32::MAX))
        .execute(transaction)
        .await?;
        Ok(())
    }
}

/// A job that this worker may run until its lease ends.
#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct Claim {
    pub id: i64,
    pub kind: String,
    pub payload: Value,
    pub attempt: i32,
}

/// Room for one more kind of job.
#[derive(Debug, Clone)]
pub(crate) struct Room {
    pub kind: &'static str,
    pub free: usize,
    pub running: usize,
}

/// Takes up to `limit` due jobs. Kinds with the fewest running jobs go first, so
/// a long queue of one kind does not hold up the others.
pub(crate) async fn claim(
    pool: &PgPool,
    rooms: &[Room],
    limit: usize,
    lease: Duration,
) -> sqlx::Result<Vec<Claim>> {
    let kinds: Vec<_> = rooms.iter().map(|room| room.kind).collect();
    let free: Vec<_> = rooms.iter().map(|room| room.free as i64).collect();
    let running: Vec<_> = rooms.iter().map(|room| room.running as i64).collect();
    // MATERIALIZED: running the inner part twice would lock more jobs.
    //
    // The last conditions: locking a row gives its newest version, which may have
    // been run, or cancelled and retried, since this statement began. The check of
    // the key is then out of date. The array makes Postgres find the jobs by id also
    // when it plans without knowing how many there are.
    //
    // The commit comes after the answer, so a claim we do not hear about is undone.
    let mut transaction = pool.begin().await?;
    let claims = sqlx::query_as(concat!(
        "WITH due AS MATERIALIZED (
             SELECT job.id, job.attempt, job.run_at, room.kind, room.running
             FROM unnest($1::text[], $2::bigint[], $3::bigint[]) AS room (kind, free, running)
             CROSS JOIN LATERAL (
                 SELECT id, attempt, run_at FROM jobs
                 WHERE state = 'ready' AND kind = room.kind AND run_at <= now()
                     AND NOT ",
        same_key!("jobs", "running"),
        "
                 ORDER BY run_at, id LIMIT room.free
                 FOR UPDATE SKIP LOCKED) AS job),
         ranked AS (
             SELECT id, attempt, run_at,
                 running + row_number() OVER (PARTITION BY kind ORDER BY run_at, id) AS share
             FROM due),
         picked AS MATERIALIZED (
             SELECT id, attempt, run_at FROM ranked ORDER BY share, run_at, id LIMIT $4)
         UPDATE jobs SET state = 'running', attempt = jobs.attempt + 1, locked_until = now() + $5
         FROM picked WHERE jobs.id = ANY(ARRAY(SELECT id FROM picked)) AND jobs.id = picked.id
             AND jobs.attempt = picked.attempt AND jobs.run_at = picked.run_at
         RETURNING jobs.id, kind, payload, jobs.attempt"
    ))
    .bind(kinds)
    .bind(free)
    .bind(running)
    .bind(limit as i64)
    .bind(interval(lease))
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(claims)
}

/// Extends the leases of the claims that are still valid, and returns those. The
/// lease of a cancelled job ends as it is, in case its worker is dead.
pub(crate) async fn renew(
    pool: &PgPool,
    claims: &[(i64, i32)],
    lease: Duration,
) -> sqlx::Result<Vec<(i64, i32)>> {
    let (ids, attempts): (Vec<_>, Vec<_>) = claims.iter().copied().unzip();
    sqlx::query_as(concat!(
        "UPDATE jobs SET locked_until = now() + $3
         FROM unnest($1::bigint[], $2::integer[]) AS claim (id, attempt)
         WHERE jobs.id = claim.id AND jobs.attempt = claim.attempt AND state = 'running'
             AND last_error IS DISTINCT FROM ",
        cancelled!(),
        " RETURNING jobs.id, jobs.attempt"
    ))
    .bind(ids)
    .bind(attempts)
    .bind(interval(lease))
    .fetch_all(pool)
    .await
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Outcome {
    Done,
    Retry(String),
    Fatal(String),
    /// Stopped by us, so the attempt does not count.
    Release,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Backoff {
    pub first: Duration,
    pub max: Duration,
}

/// Records how an attempt ended. `None`: the claim was no longer valid, and
/// nothing changed.
pub(crate) async fn settle(
    pool: &PgPool,
    (id, attempt): (i64, i32),
    outcome: &Outcome,
    backoff: Backoff,
) -> sqlx::Result<Option<JobState>> {
    let (how, error) = match outcome {
        Outcome::Done => ("done", None),
        Outcome::Retry(error) => ("retry", Some(clean(error))),
        Outcome::Fatal(error) => ("failed", Some(clean(error))),
        Outcome::Release => ("release", None),
    };
    loop {
        let state = sqlx::query_scalar(end_attempts!(
            "SELECT * FROM jobs WHERE id = $5 AND attempt = $6 AND state = 'running' FOR UPDATE"
        ))
        .bind(interval(backoff.first))
        .bind(interval(backoff.max))
        .bind(how)
        .bind(&error)
        .bind(id)
        .bind(attempt)
        .fetch_optional(pool)
        .await;
        if !key_taken(&state) {
            return state;
        }
    }
}

/// Frees jobs whose lease ended: their worker died or lost the database. The
/// attempt counts, or a job that kills its process would do so forever.
///
/// One statement per job: holding several could deadlock with a transaction that
/// adds their keys. A job whose key is in an open transaction is left for later. In
/// random order, so that such jobs do not use up the `time` of the others.
pub(crate) async fn recover(
    pool: &PgPool,
    backoff: Backoff,
    lease: Duration,
    time: Duration,
) -> sqlx::Result<usize> {
    let started = Instant::now();
    // After the clock was ahead for a while, a lease can end in years. Its worker may
    // be alive, so this does not end it, and leaves time to renew it.
    sqlx::query(
        "UPDATE jobs SET locked_until = now() + $1 WHERE id = ANY(ARRAY(
             SELECT id FROM jobs WHERE state = 'running' AND locked_until > now() + $1
             FOR UPDATE SKIP LOCKED))",
    )
    .bind(interval(longest_lease(lease)))
    .execute(pool)
    .await?;
    let expired: Vec<(i64, i32)> = sqlx::query_as(
        "SELECT id, attempt FROM jobs WHERE state = 'running' AND locked_until <= now()
         ORDER BY random() LIMIT $1",
    )
    .bind(BATCH)
    .fetch_all(pool)
    .await?;
    let mut freed = 0;
    for (id, attempt) in expired {
        if started.elapsed() >= time {
            break;
        }
        let state: sqlx::Result<Option<JobState>> = loop {
            let state = sqlx::query_scalar(end_attempts!(
                "SELECT * FROM jobs WHERE id = $5 AND attempt = $6 AND state = 'running'
                     AND locked_until <= now() FOR UPDATE SKIP LOCKED"
            ))
            .bind(interval(backoff.first))
            .bind(interval(backoff.max))
            .bind("retry")
            .bind("The worker stopped or lost the database.")
            .bind(id)
            .bind(attempt)
            .fetch_optional(pool)
            .await;
            if !key_taken(&state) {
                break state;
            }
        };
        // The next look tries it again.
        if !lock_timed_out(&state) {
            freed += usize::from(state?.is_some());
        }
    }
    Ok(freed)
}

/// Longer than any worker takes, also one with other settings.
fn longest_lease(lease: Duration) -> Duration {
    10 * lease
}

fn lock_timed_out<T>(result: &sqlx::Result<T>) -> bool {
    let Err(sqlx::Error::Database(error)) = result else {
        return false;
    };
    error.code().as_deref() == Some("55P03")
}

/// Between looking for a waiting job with the same key and becoming `ready`, one
/// can be added. The next try sees it.
fn key_taken<T>(result: &sqlx::Result<T>) -> bool {
    matches!(result, Err(sqlx::Error::Database(error)) if error.is_unique_violation())
}

/// Postgres text has no NUL, and an error can be a whole response body.
fn clean(error: &str) -> String {
    // This text has a meaning in the table.
    if error == cancelled!().trim_matches('\'') {
        return "Cancelled by the job.".into();
    }
    let error = error.chars().filter(|c| *c != '\0').take(2000);
    error.collect()
}

/// Creates a schedule for each kind, or changes its interval. New ones are due
/// at once.
pub(crate) async fn register(pool: &PgPool, every: &[(&str, Duration)]) -> sqlx::Result<()> {
    let (kinds, every): (Vec<_>, Vec<_>) = every
        .iter()
        .map(|(kind, every)| (*kind, interval(*every)))
        .unzip();
    sqlx::query(
        "INSERT INTO schedules (name, kind, every, next_run_at)
         SELECT kind, kind, every, now()
         FROM unnest($1::text[], $2::interval[]) AS new (kind, every) ORDER BY kind
         ON CONFLICT (name) DO UPDATE SET every = excluded.every,
             next_run_at = least(schedules.next_run_at, now() + excluded.every)
         WHERE schedules.every <> excluded.every",
    )
    .bind(kinds)
    .bind(every)
    .execute(pool)
    .await?;
    Ok(())
}

/// Adds the jobs of due schedules. The next time stays on the grid of the
/// interval and is always in the future, so missed runs become a single one.
///
/// One statement per kind, like [`recover`]: a key can be held by a transaction.
pub(crate) async fn trigger(pool: &PgPool, kinds: &[&str], time: Duration) -> sqlx::Result<usize> {
    let started = Instant::now();
    // After the clock was ahead for a while, the next time can be in years.
    sqlx::query(
        "UPDATE schedules SET next_run_at = now() + every WHERE name = ANY(ARRAY(
             SELECT name FROM schedules WHERE name = ANY($1) AND next_run_at > now() + every
             FOR UPDATE SKIP LOCKED))",
    )
    .bind(kinds)
    .execute(pool)
    .await?;
    let due: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM schedules WHERE name = ANY($1) AND next_run_at <= now()
         ORDER BY random()",
    )
    .bind(kinds)
    .fetch_all(pool)
    .await?;
    let mut added = 0;
    for name in due {
        if started.elapsed() >= time {
            break;
        }
        let result = sqlx::query(concat!(
            "WITH due AS (
                 UPDATE schedules SET next_run_at = date_bin(every, now(), next_run_at) + every
                 WHERE name = ANY(ARRAY(
                     SELECT name FROM schedules WHERE name = $1 AND next_run_at <= now()
                     FOR UPDATE SKIP LOCKED))
                 RETURNING kind, payload),
             added AS (
                 INSERT INTO jobs (kind, payload, unique_key, run_at, max_attempts)
                 SELECT kind, payload, $2, now(), $3 FROM due
                 ",
            if_one_waits!(),
            "
                 RETURNING id)
             SELECT ",
            notify!("wake"),
            " FROM added"
        ))
        .bind(name)
        .bind(SCHEDULE_KEY)
        .bind(ATTEMPTS)
        .execute(pool)
        .await;
        if !lock_timed_out(&result) {
            added += usize::from(result?.rows_affected() > 0);
        }
    }
    Ok(added)
}

/// Seconds until there is something to do; zero or less when it is due.
#[derive(Debug, Clone, Copy, PartialEq, sqlx::FromRow)]
pub(crate) struct Next {
    pub ready: Option<f64>,
    pub schedule: Option<f64>,
    pub expired: Option<f64>,
}

/// What an idle worker asks. `ready` are the kinds it has room for. Times that are too
/// far away to be true are due, so that [`recover`] and [`trigger`] correct them.
pub(crate) async fn next(
    pool: &PgPool,
    ready: &[&str],
    scheduled: &[&str],
    lease: Duration,
) -> sqlx::Result<Next> {
    sqlx::query_as(concat!(
        "SELECT
             extract(epoch FROM (
                 SELECT min(job.run_at) FROM unnest($1::text[]) AS room (kind)
                 CROSS JOIN LATERAL (
                     SELECT run_at FROM jobs WHERE state = 'ready' AND kind = room.kind
                         AND NOT ",
        same_key!("jobs", "running"),
        "
                     ORDER BY run_at LIMIT 1) AS job) - now())::float8 AS ready,
             extract(epoch FROM (
                 SELECT min(CASE WHEN next_run_at > now() + every THEN now() ELSE next_run_at END)
                 FROM schedules WHERE name = ANY($2))
                 - now())::float8 AS schedule,
             extract(epoch FROM (
                 SELECT min(CASE WHEN locked_until > now() + $3 THEN now() ELSE locked_until END)
                 FROM jobs WHERE state = 'running')
                 - now())::float8 AS expired"
    ))
    .bind(ready)
    .bind(scheduled)
    .bind(interval(longest_lease(lease)))
    .fetch_one(pool)
    .await
}

/// Deletes one batch of jobs that finished longer ago than `age`.
pub(crate) async fn clean_up(pool: &PgPool, state: JobState, age: Duration) -> sqlx::Result<bool> {
    // The second condition on the state is what lets Postgres use the index.
    let query = sqlx::query(
        "DELETE FROM jobs WHERE id = ANY(ARRAY(
             SELECT id FROM jobs
             WHERE state = $1 AND state IN ('done', 'failed') AND finished_at < now() - $2
             ORDER BY finished_at LIMIT $3 FOR UPDATE SKIP LOCKED))",
    )
    .bind(state)
    .bind(interval(age))
    .bind(BATCH);
    Ok(query.execute(pool).await?.rows_affected() == BATCH as u64)
}

/// Runs a failed job again, or a waiting one now.
pub(crate) async fn retry(pool: &PgPool, id: i64) -> Result<(), ApiError> {
    let result = sqlx::query(concat!(
        "WITH retried AS (
             UPDATE jobs SET state = 'ready', finished_at = NULL, run_at = now(),
                 last_error = NULL,
                 max_attempts = CASE state
                     WHEN 'failed' THEN least(attempt, 2147483647 - $2) + $2
                     ELSE max_attempts END
             WHERE id = $1 AND state IN ('ready', 'failed') RETURNING id)
         SELECT ",
        notify!("wake"),
        " FROM retried"
    ))
    .bind(id)
    .bind(ATTEMPTS)
    .execute(pool)
    .await;
    match result {
        Ok(done) if done.rows_affected() == 1 => Ok(()),
        Ok(_) => Err(wrong_state(pool, id).await?),
        Err(sqlx::Error::Database(error)) if error.is_unique_violation() => Err(
            ApiError::Conflict("A newer job with the same key is already waiting.".into()),
        ),
        Err(error) => Err(error.into()),
    }
}

/// Fails a waiting job. A running one is marked, and fails when its worker has
/// stopped it, at the end of the lease at the latest.
pub(crate) async fn cancel(pool: &PgPool, id: i64) -> Result<(), ApiError> {
    let done = sqlx::query(concat!(
        "WITH cancelled AS (
             UPDATE jobs SET last_error = ",
        cancelled!(),
        ",
                 state = CASE state WHEN 'ready' THEN 'failed' ELSE state END,
                 finished_at = CASE state WHEN 'ready' THEN now() END
             WHERE id = $1 AND state IN ('ready', 'running') RETURNING id)
         SELECT ",
        notify!("cancel"),
        " FROM cancelled"
    ))
    .bind(id)
    .execute(pool)
    .await?;
    if done.rows_affected() == 1 {
        return Ok(());
    }
    Err(wrong_state(pool, id).await?)
}

async fn wrong_state(pool: &PgPool, id: i64) -> Result<ApiError, ApiError> {
    let state: Option<JobState> = sqlx::query_scalar("SELECT state FROM jobs WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(match state {
        None => ApiError::NotFound,
        Some(JobState::Running) => ApiError::Conflict("The job is running.".into()),
        Some(_) => ApiError::Conflict("The job is already finished.".into()),
    })
}
