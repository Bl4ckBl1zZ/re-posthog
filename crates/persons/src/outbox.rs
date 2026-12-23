//! Moves changes from `person_outbox` to ClickHouse.
//!
//! Ids are not committed in their order, so "everything after the last one" would
//! miss rows. Instead: read rows, insert them, delete exactly those. A crash in
//! between inserts them twice, which is harmless, because the highest version wins.
//! Nothing here locks rows, so a ClickHouse that is down only makes the table grow.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use app_core::clickhouse::{self, ClickHouse};
use app_core::context::Context;
use sqlx::PgPool;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

const TABLES: [(&str, &str); 3] = [
    ("person", "INSERT INTO persons FORMAT JSONEachRow"),
    (
        "override",
        "INSERT INTO person_overrides FORMAT JSONEachRow",
    ),
    ("group", "INSERT INTO groups FORMAT JSONEachRow"),
];

/// Rows and bytes of text of one round. It is in memory about twice.
const MAX_ROWS: i64 = 20_000;
const MAX_BYTES: i64 = 8 * 1024 * 1024;

/// Time between two rounds, so that ClickHouse gets few parts.
const PAUSE: Duration = Duration::from_secs(2);
const MAX_PAUSE: Duration = Duration::from_secs(60);
/// How often the size and age are read.
const MEASURE: Duration = Duration::from_secs(15);

/// State of the outbox, for monitoring.
#[derive(Debug, Default)]
pub struct Metrics {
    rows: AtomicU64,
    lag_seconds: AtomicU64,
    failures: AtomicU64,
    sent: AtomicU64,
}

impl Metrics {
    /// Rows that wait. Read every 15 seconds.
    pub fn rows(&self) -> u64 {
        self.rows.load(Ordering::Relaxed)
    }

    /// How long the oldest row has been waiting, or 0.
    pub fn lag_seconds(&self) -> u64 {
        self.lag_seconds.load(Ordering::Relaxed)
    }

    /// Rounds that failed since the start.
    pub fn failures(&self) -> u64 {
        self.failures.load(Ordering::Relaxed)
    }

    /// Rows sent since the start.
    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }
}

static METRICS: Metrics = Metrics {
    rows: AtomicU64::new(0),
    lag_seconds: AtomicU64::new(0),
    failures: AtomicU64::new(0),
    sent: AtomicU64::new(0),
};

pub fn metrics() -> &'static Metrics {
    &METRICS
}

/// Never names the values of a row.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("Postgres: {0}")]
    Postgres(#[from] sqlx::Error),
    #[error("{0}")]
    ClickHouse(#[from] clickhouse::Error),
}

/// One round at a time in this process, so that jobs that need an empty outbox do not
/// send the same rows.
static ROUND: Mutex<()> = Mutex::const_new(());

/// Sends one batch. Returns how many rows it had, and if more were waiting.
pub(crate) async fn send(pool: &PgPool, clickhouse: &ClickHouse) -> Result<(usize, bool), Error> {
    let _round = ROUND.lock().await;
    let (ids, has_more) = insert(pool, clickhouse).await?;
    if !ids.is_empty() {
        delete(pool, &ids).await?;
        METRICS.sent.fetch_add(ids.len() as u64, Ordering::Relaxed);
    }
    Ok((ids.len(), has_more))
}

pub(crate) async fn insert(
    pool: &PgPool,
    clickhouse: &ClickHouse,
) -> Result<(Vec<i64>, bool), Error> {
    // Postgres adds up the sizes without reading the rows that do not fit.
    let rows: Vec<(i64, String, String, i64)> = sqlx::query_as(
        "SELECT id, kind, payload::text, found FROM (
             SELECT id, kind, payload, sum(bytes) OVER (ORDER BY id) AS total,
                 row_number() OVER (ORDER BY id) AS position, count(*) OVER () AS found
             FROM (SELECT * FROM person_outbox ORDER BY id LIMIT $1) AS first
         ) AS rows
         WHERE total <= $2 OR position = 1 ORDER BY id",
    )
    .bind(MAX_ROWS)
    .bind(MAX_BYTES)
    .fetch_all(pool)
    .await?;
    let found = rows.first().map_or(0, |(_, _, _, found)| *found);
    let has_more = found == MAX_ROWS || found > rows.len() as i64;
    let mut ids = Vec::with_capacity(rows.len());
    let mut data = TABLES.map(|_| String::new());
    for (id, kind, row, _) in rows {
        ids.push(id);
        let table = TABLES.iter().position(|(of, _)| *of == kind);
        if let Some(data) = table.and_then(|table| data.get_mut(table)) {
            data.push_str(&row);
            data.push('\n');
        }
    }
    for ((_, insert), data) in TABLES.into_iter().zip(data) {
        if !data.is_empty() {
            clickhouse
                .statement(insert)
                .insert(data.into(), None)
                .await?;
        }
    }
    Ok((ids, has_more))
}

async fn delete(pool: &PgPool, ids: &[i64]) -> Result<(), Error> {
    let delete = sqlx::query("DELETE FROM person_outbox WHERE id = ANY($1)");
    delete.bind(ids).execute(pool).await?;
    Ok(())
}

/// Sends everything that is committed now.
pub(crate) async fn flush(pool: &PgPool, clickhouse: &ClickHouse) -> Result<(), Error> {
    let last: Option<i64> = sqlx::query_scalar("SELECT max(id) FROM person_outbox")
        .fetch_one(pool)
        .await?;
    let Some(last) = last else {
        return Ok(());
    };
    loop {
        let waits: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT FROM person_outbox WHERE id <= $1)")
                .bind(last)
                .fetch_one(pool)
                .await?;
        if !waits {
            return Ok(());
        }
        send(pool, clickhouse).await?;
    }
}

/// The age is that of the version in the row, which is a time for all but copied
/// rows.
pub(crate) async fn measure(pool: &PgPool) -> Result<(), sqlx::Error> {
    let (rows, lag): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM person_outbox),
             coalesce((SELECT greatest(0, extract(epoch FROM now())
                     - (payload->>'version')::bigint / 1000000)::bigint
                 FROM person_outbox WHERE (payload->>'version')::bigint > 1000000000000000
                 ORDER BY id LIMIT 1), 0)",
    )
    .fetch_one(pool)
    .await?;
    METRICS.rows.store(rows as u64, Ordering::Relaxed);
    METRICS.lag_seconds.store(lag as u64, Ordering::Relaxed);
    Ok(())
}

pub(crate) async fn run(context: &Context, stop: &CancellationToken) {
    let mut pause = PAUSE;
    let mut measured: Option<tokio::time::Instant> = None;
    loop {
        if measured.is_none_or(|last| last.elapsed() >= MEASURE) {
            if let Err(error) = measure(&context.postgres).await {
                tracing::warn!(%error, "cannot read the size of the person outbox");
            }
            measured = Some(tokio::time::Instant::now());
        }
        // Not stopped half way: that would only send rows twice.
        match send(&context.postgres, &context.clickhouse).await {
            // More waits.
            Ok((_, true)) if !stop.is_cancelled() => {
                pause = PAUSE;
                continue;
            }
            Ok(_) => pause = PAUSE,
            Err(error) => {
                METRICS.failures.fetch_add(1, Ordering::Relaxed);
                tracing::warn!(%error, "person changes wait for ClickHouse");
                pause = (pause * 2).min(MAX_PAUSE);
            }
        }
        tokio::select! {
            () = stop.cancelled() => return,
            () = tokio::time::sleep(pause) => {}
        }
    }
}
