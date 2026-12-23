//! Deletes events that are older than their project keeps them. Off by default.

use std::time::Duration;

use app_core::context::Context;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler};
use app_core::migration;
use async_trait::async_trait;
use chrono::{DateTime, Days, NaiveDate, Utc};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::events::{Alone, Retry, TIMEOUT};

/// Teams in one statement. Each statement looks at every part of the table.
const TEAMS: usize = 200;

pub(crate) struct Expire;

#[async_trait]
impl JobHandler for Expire {
    fn kind(&self) -> &'static str {
        "events.expire"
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
        expire(context, Utc::now(), &stop)
            .await
            .map_err(|error| error.0)
    }
}

/// Whole days in UTC, so that a day is either there or not. The weekly purge frees the
/// space on the disk.
pub(crate) async fn expire(
    context: &Context,
    now: DateTime<Utc>,
    stop: &CancellationToken,
) -> Result<(), Retry> {
    let limits: Vec<(TeamId, i32)> = sqlx::query_as(
        "SELECT id, event_retention_days FROM teams
         WHERE event_retention_days IS NOT NULL ORDER BY id",
    )
    .fetch_all(&context.postgres)
    .await?;
    let old: Vec<(TeamId, NaiveDate)> = limits
        .into_iter()
        .filter_map(|(team, days)| {
            let days = Days::new(u64::try_from(days).ok().filter(|days| *days > 0)?);
            let first = now.date_naive().checked_sub_days(days)?;
            Some((team, first))
        })
        .collect();
    let mut alone: Option<Alone> = None;
    for teams in old.chunks(TEAMS) {
        let either = |condition: fn(&(TeamId, NaiveDate)) -> String| {
            teams.iter().map(condition).collect::<Vec<_>>().join(" OR ")
        };
        let old = either(|(team, first)| {
            format!("(team_id = {team} AND timestamp < toDateTime64('{first} 00:00:00', 6, 'UTC'))")
        });
        let first = context
            .clickhouse
            .statement(format!("SELECT version FROM events WHERE {old} LIMIT 1"))
            .timeout(TIMEOUT);
        if first.rows::<serde::de::IgnoredAny>().await?.is_empty() {
            continue;
        }
        let alone = match &mut alone {
            Some(alone) => alone,
            none => {
                let alone = none.insert(Alone::wait(context, stop).await?);
                // Only with the lock is the answer true until the end. The migration
                // compares what it copied, and the job runs again tomorrow.
                if migration::is_open(&context.postgres).await? {
                    return Ok(());
                }
                alone
            }
        };
        // First, so that a crash leaves events, and the next run finds them. Sessions have
        // a row for each day.
        let days = either(|(team, first)| format!("(team_id = {team} AND day < '{first}')"));
        let delete = format!("DELETE FROM sessions WHERE {days}");
        alone
            .change(context.clickhouse.statement(delete), stop)
            .await?;
        let delete = format!("DELETE FROM events WHERE {old}");
        alone
            .change(context.clickhouse.statement(delete), stop)
            .await?;
    }
    Ok(())
}
