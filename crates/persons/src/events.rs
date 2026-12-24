//! What the jobs that change stored events share.

use std::time::Duration;

use app_core::clickhouse;
use app_core::context::Context;
use app_core::jobs::JobError;
use app_core::log::{Consumer, LogError, Stream};
use serde::Deserialize;
use sqlx::{Connection, PgConnection};
use tokio_util::sync::CancellationToken;

use crate::outbox;

/// One statement on many events of a small machine takes long.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(3 * 3600);

impl From<outbox::Error> for Retry {
    fn from(error: outbox::Error) -> Self {
        Self(JobError::Retry(error.to_string()))
    }
}

/// Everything that goes wrong in these jobs is tried again.
pub(crate) struct Retry(pub(crate) JobError);

impl From<sqlx::Error> for Retry {
    fn from(error: sqlx::Error) -> Self {
        Self(JobError::Retry(format!("Postgres: {error}")))
    }
}

impl From<clickhouse::Error> for Retry {
    fn from(error: clickhouse::Error) -> Self {
        Self(JobError::Retry(error.to_string()))
    }
}

impl From<&str> for Retry {
    fn from(error: &str) -> Self {
        Self(JobError::Retry(error.into()))
    }
}

/// Every job that changes stored events holds this, in any process. Otherwise one would
/// look for events by the person that another one is changing at that moment.
pub(crate) struct Alone(PgConnection);

/// "events", and 1.
pub(crate) const LOCK: i64 = 0x6576_656e_7473_0001;
/// How long a job waits for another one before it is tried again later.
const WAIT_SECONDS: u32 = 600;

impl Alone {
    pub(crate) async fn wait(context: &Context, stop: &CancellationToken) -> Result<Self, Retry> {
        // Not from the pool: a job can take hours.
        let options = context.postgres.connect_options();
        let mut connection = PgConnection::connect_with(&options).await?;
        for _ in 0..WAIT_SECONDS {
            let is_ours: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
                .bind(LOCK)
                .fetch_one(&mut connection)
                .await?;
            if is_ours {
                end_earlier_changes(context, stop).await?;
                return Ok(Self(connection));
            }
            pause(stop).await?;
        }
        Err("another job is changing events".into())
    }

    /// Runs a statement that changes stored rows. Each one makes ClickHouse look at
    /// every part of the table, also if it names a partition. So few large ones are
    /// much cheaper than one for each month.
    pub(crate) async fn change(
        &mut self,
        statement: clickhouse::Statement<'_>,
        stop: &CancellationToken,
    ) -> Result<(), Retry> {
        // The lock ends with its connection.
        self.0.ping().await?;
        let statement = statement.timeout(TIMEOUT);
        let statement = statement.setting("mutations_sync", 1);
        let statement = statement.setting("lightweight_deletes_sync", 1);
        tokio::select! {
            // ClickHouse goes on with it, and the next job waits for that.
            () = stop.cancelled() => Err("stopped".into()),
            done = statement.execute() => {
                done?;
                Ok(())
            }
        }
    }
}

/// The same for other crates: as long as it exists, no job here changes stored events.
pub struct EventsLock(Alone);

impl EventsLock {
    pub async fn wait(context: &Context, stop: &CancellationToken) -> Result<Self, JobError> {
        let alone = Alone::wait(context, stop).await;
        alone.map(Self).map_err(|error| error.0)
    }

    /// Everything that Postgres has about persons and groups is in ClickHouse after this.
    pub async fn flush(&self, context: &Context) -> Result<(), JobError> {
        let done = outbox::flush(&context.postgres, &context.clickhouse).await;
        done.map_err(|error| Retry::from(error).0)
    }

    /// Runs a statement that changes stored rows.
    pub async fn change(
        &mut self,
        statement: clickhouse::Statement<'_>,
        stop: &CancellationToken,
    ) -> Result<(), JobError> {
        let done = self.0.change(statement, stop).await;
        done.map_err(|error| error.0)
    }
}

/// ClickHouse goes on with a change after the process that asked for it is gone. The same for
/// sessions that are being made: they are what the events said when that began, so whatever
/// deletes or changes events now has to come after them, or they would bring back what is gone.
async fn end_earlier_changes(context: &Context, stop: &CancellationToken) -> Result<(), Retry> {
    #[derive(Deserialize)]
    struct Running {
        all: String,
        without_table: String,
    }
    // One that needs the table of an earlier fold would fail for ever without it, and
    // hold up all later ones.
    let without_table = format!(
        "latest_fail_reason != '' AND position(command, '{}') > 0",
        crate::fold::TABLE
    );
    let condition = "database = currentDatabase() AND NOT is_done
        AND table IN ('events', 'person_overrides', 'persons', 'sessions', 'sessions_changed')";
    for _ in 0..WAIT_SECONDS {
        let running = context.clickhouse.statement(format!(
            "SELECT toString(count()) AS all, toString(countIf({without_table})) AS without_table
             FROM system.mutations WHERE {condition}"
        ));
        let running: Vec<Running> = running.rows().await?;
        if running.iter().all(|running| running.all == "0") {
            let making = context.clickhouse.statement(
                "SELECT 1 FROM system.processes WHERE current_database = currentDatabase()
                     AND startsWith(query, 'INSERT INTO sessions ') LIMIT 1",
            );
            if making.execute().await?.is_empty() {
                return Ok(());
            }
            pause(stop).await?;
            continue;
        }
        if running.iter().any(|running| running.without_table != "0") {
            let kill = format!("KILL MUTATION WHERE {condition} AND {without_table} SYNC");
            context.clickhouse.statement(kill).execute().await?;
            continue;
        }
        pause(stop).await?;
    }
    Err("an earlier change of events is not finished".into())
}

/// Whether a job of the server is changing stored events at this moment.
pub async fn are_changing(postgres: &sqlx::PgPool) -> Result<bool, sqlx::Error> {
    // Given back when the statement ends.
    let is_free: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock_shared($1)")
        .bind(LOCK)
        .fetch_one(postgres)
        .await?;
    Ok(!is_free)
}

async fn pause(stop: &CancellationToken) -> Result<(), Retry> {
    tokio::select! {
        () = stop.cancelled() => Err("stopped".into()),
        () = tokio::time::sleep(Duration::from_secs(1)) => Ok(()),
    }
}

/// Waits until every event whose person was decided before this call is stored.
/// Without that, a job would miss the events that are on their way.
pub(crate) async fn settle(context: &Context, stop: &CancellationToken) -> Result<(), Retry> {
    outbox::flush(&context.postgres, &context.clickhouse).await?;
    let position = || context.log.position(Stream::Events, Consumer::Ingest);
    let target = match position().await {
        Ok(position) => position.prepared,
        // Nothing has ever been ingested.
        Err(LogError::NotRegistered) => None,
        Err(_) => return Err("the event log cannot be read".into()),
    };
    let Some(target) = target else {
        return Ok(());
    };
    for _ in 0..60 {
        match position().await {
            Ok(position) if position.committed >= target => return Ok(()),
            Ok(_) => {}
            Err(_) => return Err("the event log cannot be read".into()),
        }
        pause(stop).await?;
    }
    Err("events are waiting to be stored".into())
}

/// Splits values so that each part fits in the parameters of one statement, also
/// when every byte of them is escaped.
pub(crate) fn parts<T>(values: Vec<T>, text: impl Fn(&T) -> &str) -> Vec<Vec<T>> {
    const MAX: usize = 45_000;
    let mut parts = vec![];
    let mut size = MAX;
    for value in values {
        let text = text(&value);
        let escaped = text.bytes().map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => 1,
            b'\\' | b'\'' => 6,
            _ => 3,
        });
        // Quotes and a comma, and the uuid that some statements send with it.
        let own = escaped.sum::<usize>() + 9 + 45;
        if size + own > MAX || parts.is_empty() {
            parts.push(vec![]);
            size = 0;
        }
        size += own;
        if let Some(part) = parts.last_mut() {
            part.push(value);
        }
    }
    parts
}
