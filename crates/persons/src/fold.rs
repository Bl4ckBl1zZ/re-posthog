//! Writes merges into the stored events, so that queries have fewer overrides to
//! apply.
//!
//! 1. Copy the overrides that exist now, in a table that is kept in memory.
//! 2. Wait until all events whose person was decided before that are stored.
//! 3. Correct the events, one month at a time. Only the column `person_id` is
//!    written again, and only in parts that need it.
//! 4. Remove the overrides up to the copied versions. A newer one stays.
//!
//! Not while a migration is open: copied events arrive with the person that the old
//! instance stored, and need the overrides, also those from here.
//!
//! A crash at any point leaves overrides that are applied once more.

use std::collections::HashMap;
use std::time::Duration;

use app_core::context::Context;
use app_core::jobs::{JobError, JobHandler};
use app_core::migration;
use async_trait::async_trait;
use chrono::Utc;
use serde::Deserialize;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::events::{Alone, MONTH, Month, Retry, TIMEOUT, settle};

/// Overrides per run. About 40 MB of memory in ClickHouse.
const MAX: u64 = 200_000;
/// Fewer overrides than this wait until the oldest one is a week old: they cost
/// queries little, and a run reads all events.
const MIN: u64 = 10_000;
const MAX_AGE: Duration = Duration::from_secs(7 * 86_400);

pub(crate) const TABLE: &str = "person_overrides_folding";
/// One column, because such a table can only be read again if its key is one.
const JOINED: &str = "concat(toString(team_id), ' ', distinct_id)";

pub(crate) struct Fold;

#[async_trait]
impl JobHandler for Fold {
    fn kind(&self) -> &'static str {
        "persons.fold_overrides"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(86_400))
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
        let run = async {
            if is_worth_it(context).await? {
                fold(context, &stop).await?;
            }
            Ok(())
        };
        run.await.map_err(|error: Retry| error.0)
    }
}

async fn is_worth_it(context: &Context) -> Result<bool, Retry> {
    #[derive(Deserialize)]
    struct Waiting {
        overrides: u64,
        oldest: u64,
    }
    let waiting = context.clickhouse.statement(
        "SELECT toUInt64(count()) AS overrides, min(version) AS oldest FROM person_overrides",
    );
    let waiting = waiting.setting("output_format_json_quote_64bit_integers", 0);
    let waiting: Vec<Waiting> = waiting.rows().await?;
    let limit = (Utc::now() - MAX_AGE).timestamp_micros().unsigned_abs();
    let is_due = |waiting: &Waiting| waiting.overrides >= MIN || waiting.oldest < limit;
    Ok(waiting
        .iter()
        .any(|waiting| waiting.overrides > 0 && is_due(waiting)))
}

pub(crate) async fn fold(context: &Context, stop: &CancellationToken) -> Result<(), Retry> {
    let mut alone = Alone::wait(context, stop).await?;
    if migration::is_open(&context.postgres).await? {
        return Ok(());
    }
    let run = |sql: String| {
        let statement = context.clickhouse.statement(sql).timeout(TIMEOUT);
        statement.setting("max_threads", 2)
    };
    run(format!("DROP TABLE IF EXISTS {TABLE} SYNC"))
        .execute()
        .await?;
    // Otherwise an old row that is still in the outbox could come after its removal.
    crate::outbox::flush(&context.postgres, &context.clickhouse).await?;
    let until = Utc::now().timestamp_micros();
    run(format!(
        "CREATE TABLE {TABLE} (key String, team_id Int64, distinct_id String, person_id UUID,
             version UInt64, is_deleted UInt8)
         ENGINE = Join(ANY, LEFT, key) SETTINGS join_use_nulls = 0"
    ))
    .execute()
    .await?;
    run(format!(
        "INSERT INTO {TABLE} SELECT {JOINED}, team_id, distinct_id, person_id, version,
             is_deleted FROM person_overrides FINAL LIMIT {MAX}"
    ))
    .execute()
    .await?;
    settle(context, stop).await?;

    let database = &context.config.clickhouse.database;
    let table = format!("{database}.{TABLE}")
        .replace('\\', "\\\\")
        .replace('\'', "\\'");
    let key = "team_id, distinct_id";
    // Later events have the right person already. Someone who was deleted and came
    // back in the meantime must not get the person from before.
    let wrong = format!(
        "({key}) IN (SELECT {key} FROM {TABLE} WHERE is_deleted = 0)
         AND person_id != joinGet('{table}', 'person_id', {JOINED})
         AND created_at <= fromUnixTimestamp64Micro({until})"
    );
    let months = run(format!(
        "SELECT DISTINCT {MONTH} AS month FROM events WHERE {wrong}"
    ));
    let months: Vec<HashMap<String, Month>> = months.rows().await?;
    let mut months: Vec<_> = months.into_iter().flat_map(HashMap::into_values).collect();
    months.sort_unstable();
    for month in months {
        if stop.is_cancelled() {
            return Err("stopped".into());
        }
        alone.check().await?;
        let update = run(format!(
            "ALTER TABLE events UPDATE person_id = joinGet('{table}', 'person_id', {JOINED})
             IN PARTITION {} WHERE {wrong}",
            month.0
        ));
        update.setting("mutations_sync", 1).execute().await?;
    }
    // Nobody can open a migration until the overrides are gone.
    let mut transaction = context.postgres.begin().await?;
    if !migration::is_open(&mut *transaction).await? {
        alone.check().await?;
        let remove = run(format!(
            "ALTER TABLE person_overrides DELETE WHERE ({key}) IN (SELECT {key} FROM {TABLE})
                 AND version <= joinGet('{table}', 'version', {JOINED})"
        ));
        remove
            .setting("mutations_sync", 1)
            .execute()
            .await?;
    }
    transaction.rollback().await?;
    run(format!("DROP TABLE {TABLE} SYNC")).execute().await?;
    Ok(())
}
