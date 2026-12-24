//! Finds issues that suddenly come much more often than before, by PostHog's rule: the last
//! five minutes against the average of the 55 minutes before.

use std::collections::HashMap;
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::messages::{self, Change};

/// Seconds that are counted together.
const BUCKET: i64 = 300;
/// The current one and those before.
const BUCKETS: usize = 12;
/// Issues with enough exceptions, of all teams together.
const MOST: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, sqlx::FromRow)]
pub struct Settings {
    pub multiplier: i32,
    pub threshold: i32,
    pub snooze_minutes: i32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            multiplier: 10,
            threshold: 500,
            snooze_minutes: 10,
        }
    }
}

pub struct Spikes;

#[async_trait]
impl JobHandler for Spikes {
    fn kind(&self) -> &'static str {
        "errors.spikes"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(60))
    }

    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let found = find(context, Utc::now()).await;
        found.map_err(|error| JobError::Retry(error.to_string()))
    }
}

/// Exceptions by issue and bucket, the current one first.
type Counts = HashMap<Uuid, [Option<u64>; BUCKETS]>;

#[derive(serde::Deserialize)]
struct Active {
    team_id: i64,
    issue: Uuid,
}

#[derive(serde::Deserialize)]
struct Counted {
    issue: Uuid,
    bucket: usize,
    found: u64,
}

#[derive(serde::Deserialize)]
struct Total {
    bucket: usize,
    found: u64,
    issues: u64,
}

async fn find(context: &Context, now: DateTime<Utc>) -> Result<(), ApiError> {
    let teams: Vec<TeamId> = sqlx::query_scalar(
        "SELECT DISTINCT team_id FROM error_issues WHERE status = 'active' ORDER BY team_id",
    )
    .fetch_all(&context.postgres)
    .await?;
    if teams.is_empty() {
        return Ok(());
    }
    let rows: Vec<(TeamId, i32, i32, i32)> = sqlx::query_as(
        "SELECT team_id, multiplier, threshold, snooze_minutes FROM error_spike_settings",
    )
    .fetch_all(&context.postgres)
    .await?;
    let settings: HashMap<TeamId, Settings> = rows
        .into_iter()
        .map(|(team, multiplier, threshold, snooze_minutes)| {
            let settings = Settings {
                multiplier,
                threshold,
                snooze_minutes,
            };
            (team, settings)
        })
        .collect();
    let of = |team: &TeamId| settings.get(team).copied().unwrap_or_default();
    // Mostly none has that many, and there is nothing else to do.
    let least = teams.iter().map(|team| of(team).threshold).min();
    let active: Vec<Active> = context
        .clickhouse_read
        .statement(
            "SELECT team_id, toUUIDOrZero(assumeNotNull(p_exception_issue_id)) AS issue \
             FROM events WHERE team_id IN {teams:Array(Int64)} AND event = '$exception' \
                 AND timestamp > fromUnixTimestamp64Milli({now:Int64}) - {bucket:Int64} \
                 AND timestamp <= fromUnixTimestamp64Milli({now:Int64}) \
                 AND p_exception_issue_id IS NOT NULL \
                 AND NOT historical_migration AND version > 0 \
             GROUP BY team_id, issue HAVING count() >= {least:Int64} \
             ORDER BY count() DESC LIMIT {most:UInt64}",
        )
        .param(
            "teams",
            format!("{:?}", teams.iter().map(|team| team.0).collect::<Vec<_>>()),
        )
        .param("now", now.timestamp_millis())
        .param("bucket", BUCKET)
        .param("least", least.unwrap_or_default())
        .param("most", MOST)
        .setting("output_format_json_quote_64bit_integers", 0)
        .rows()
        .await
        .map_err(ApiError::internal)?;
    let mut by_team: HashMap<TeamId, Vec<Uuid>> = HashMap::new();
    for Active { team_id, issue } in active {
        by_team.entry(TeamId(team_id)).or_default().push(issue);
    }
    // A team that fails does not hold up the others.
    let mut result = Ok(());
    for (team, issues) in by_team {
        let found = find_in(context, team, of(&team), &issues, now).await;
        result = result.and(found);
    }
    result
}

/// Copied exceptions, which have the version 0, and those brought in later only say what is
/// usual. They never make a spike.
const RECENT: &str = "FROM events WHERE team_id = {team:Int64} AND event = '$exception' \
    AND timestamp > fromUnixTimestamp64Milli({now:Int64}) - {bucket:Int64} * {buckets:Int64} \
    AND timestamp <= fromUnixTimestamp64Milli({now:Int64}) AND p_exception_issue_id IS NOT NULL \
    AND ((NOT historical_migration AND version > 0) \
        OR timestamp <= fromUnixTimestamp64Milli({now:Int64}) - {bucket:Int64})";
/// Of an event. 0 is now.
const AGE: &str = "toUInt32(intDiv(dateDiff('millisecond', timestamp, \
    fromUnixTimestamp64Milli({now:Int64})), {bucket:Int64} * 1000)) AS bucket";

async fn find_in(
    context: &Context,
    team: TeamId,
    settings: Settings,
    issues: &[Uuid],
    now: DateTime<Utc>,
) -> Result<(), ApiError> {
    let statement = |sql: String| {
        let statement = context.clickhouse_read.statement(sql);
        let statement = statement
            .param("team", team)
            .param("now", now.timestamp_millis());
        statement
            .param("bucket", BUCKET)
            .param("buckets", BUCKETS)
            .setting("output_format_json_quote_64bit_integers", 0)
    };
    // The same event can be stored twice, and must not make a spike. For the others here it
    // does not matter: they only choose the issues, and say what is usual.
    let counted = statement(format!(
        "SELECT toUUIDOrZero(assumeNotNull(p_exception_issue_id)) AS issue, {AGE}, \
             uniqExact(uuid) AS found {RECENT} AND p_exception_issue_id IN {{issues:Array(String)}} \
         GROUP BY issue, bucket"
    ));
    let counted = counted.param_array("issues", issues.iter().map(Uuid::to_string));
    let totals = statement(format!(
        "SELECT {AGE}, count() AS found, uniqExact(p_exception_issue_id) AS issues {RECENT} \
         GROUP BY bucket"
    ));
    let (counted, totals) = tokio::try_join!(counted.rows::<Counted>(), totals.rows::<Total>())
        .map_err(ApiError::internal)?;
    let mut counts = Counts::new();
    for one in counted {
        let buckets = counts.entry(one.issue).or_default();
        if let Some(bucket) = buckets.get_mut(one.bucket) {
            *bucket = Some(one.found);
        }
    }
    let mut team_counts = [None; BUCKETS];
    for one in totals {
        if let Some(bucket) = team_counts.get_mut(one.bucket) {
            *bucket = Some((one.found, one.issues));
        }
    }
    // A new issue has nothing before, so it is compared with an issue of this team.
    let created: Vec<(Uuid, DateTime<Utc>)> = sqlx::query_as(
        "SELECT id, created_at FROM error_issues \
         WHERE team_id = $1 AND id = ANY($2) AND status = 'active'",
    )
    .bind(team)
    .bind(issues)
    .fetch_all(&context.postgres)
    .await?;
    for (id, created_at) in created {
        let Some(counts) = counts.get(&id) else {
            continue;
        };
        let age = (now - created_at).num_seconds().max(0) / BUCKET;
        let current = counts[0].unwrap_or_default();
        let baseline = baseline(counts, &team_counts, age as usize);
        if !is_spike(current, baseline, settings) {
            continue;
        }
        let mut transaction = context.postgres.begin().await?;
        let marked = sqlx::query(
            "UPDATE error_issues SET spiked_at = $3 WHERE team_id = $1 AND id = $2 \
                 AND status = 'active' \
                 AND (spiked_at IS NULL OR spiked_at <= $3 - make_interval(mins => $4))",
        )
        .bind(team)
        .bind(id)
        .bind(now)
        .bind(settings.snooze_minutes)
        .execute(&mut *transaction)
        .await?;
        if marked.rows_affected() == 1 {
            sqlx::query(
                "INSERT INTO error_spike_events \
                     (id, team_id, issue_id, detected_at, baseline, current) \
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(Uuid::now_v7())
            .bind(team)
            .bind(id)
            .bind(now)
            .bind(baseline)
            .bind(current as i64)
            .execute(&mut *transaction)
            .await?;
            let change = Change::Spiking { baseline, current };
            messages::send(context, &mut transaction, team, id, change).await?;
            transaction.commit().await?;
        }
    }
    Ok(())
}

fn is_spike(current: u64, baseline: f64, settings: Settings) -> bool {
    current >= settings.threshold.unsigned_abs().into()
        && current as f64 > baseline * f64::from(settings.multiplier)
}

/// The usual number in a bucket. `age`: buckets since the issue is there.
fn baseline(
    counts: &[Option<u64>; BUCKETS],
    team: &[Option<(u64, u64)>; BUCKETS],
    age: usize,
) -> f64 {
    let before = &counts[1..];
    let filled = before.iter().flatten().count();
    if filled == 0 {
        let rates = team.iter().flatten();
        let rates = rates.map(|&(found, issues)| found as f64 / issues.max(1) as f64);
        let rates: Vec<f64> = rates.collect();
        return rates.iter().sum::<f64>() / rates.len().max(1) as f64;
    }
    // Without any exception of the team, nobody knows if it could have come.
    let quiet = before.iter().zip(&team[1..]).take(age);
    let quiet = quiet.filter(|(own, team)| own.is_none() && team.is_some());
    before.iter().flatten().sum::<u64>() as f64 / (filled + quiet.count()) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts<T: Copy>(values: &[(usize, T)]) -> [Option<T>; BUCKETS] {
        let mut counts = [None; BUCKETS];
        for &(bucket, value) in values {
            counts[bucket] = Some(value);
        }
        counts
    }

    #[test]
    fn what_is_usual() {
        let all = counts(&(0..BUCKETS).map(|n| (n, (100, 4))).collect::<Vec<_>>());
        // Quiet buckets count from when the issue is there.
        let own = counts(&[(0, 900), (1, 30), (2, 30)]);
        assert_eq!(baseline(&own, &all, 2), 30.0);
        assert_eq!(baseline(&own, &all, 3), 20.0);
        assert_eq!(baseline(&own, &counts(&[(0, (900, 1))]), 11), 30.0);
        // A new issue is compared with the others.
        assert_eq!(baseline(&counts(&[(0, 900)]), &all, 0), 25.0);
    }

    #[test]
    fn what_is_a_spike() {
        let settings = Settings::default();
        assert!(is_spike(500, 49.9, settings));
        assert!(!is_spike(500, 50.0, settings));
        assert!(!is_spike(499, 0.0, settings));
    }
}
