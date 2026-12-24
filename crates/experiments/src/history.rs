//! Results day by day. A job stores those of the last whole day, and people can ask for
//! all days since the start. A result belongs to the settings that it was made with: after
//! a change of them, the days have to be calculated again.

use std::collections::BTreeMap;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::event::without_nul;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler, NewJob};
use async_trait::async_trait;
use chrono::{DateTime, Days, Duration, NaiveDate, TimeZone as _, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::messages;
use crate::metric::{CONVERTED_FROM, is_legacy, with_link};
use crate::results::{Subject, metric};

const FILL: &str = "experiment_results_fill";
/// After this many days people ask for the numbers themselves, as in PostHog.
const DAYS: i64 = 60;
/// Events may come this much late.
const LATE: Duration = Duration::hours(2);

fn timezone(subject: &Subject) -> Tz {
    subject.team().timezone.parse().unwrap_or(Tz::UTC)
}

/// The end of a day.
fn end_of(day: NaiveDate, timezone: Tz) -> DateTime<Utc> {
    let next = day.checked_add_days(Days::new(1)).unwrap_or(day);
    let midnight = next.and_time(chrono::NaiveTime::MIN);
    // Where the clock is put forward at midnight, the day starts an hour later.
    let local = timezone.from_local_datetime(&midnight).earliest();
    let local = local.or_else(|| {
        let later = midnight + Duration::hours(1);
        timezone.from_local_datetime(&later).earliest()
    });
    local.map_or_else(|| midnight.and_utc(), |local| local.with_timezone(&Utc))
}

impl Subject {
    /// Own and shared metrics, each with its id.
    async fn metrics(&self, db: &PgPool) -> Result<Vec<(String, Value)>, ApiError> {
        let experiment = &self.experiment;
        let shared: Vec<(Value, Value)> = sqlx::query_as(
            "SELECT m.query, l.metadata FROM experiment_saved_metric_links l \
             JOIN experiment_saved_metrics m ON m.id = l.saved_metric_id \
             WHERE l.team_id = $1 AND l.experiment_id = $2 ORDER BY l.id",
        )
        .bind(self.team().id)
        .bind(experiment.id)
        .fetch_all(db)
        .await?;
        let shared = shared
            .iter()
            .map(|(query, metadata)| with_link(query, metadata));
        let own = [&experiment.metrics, &experiment.metrics_secondary];
        let own = own.into_iter().filter_map(Value::as_array).flatten();
        let all = own.cloned().chain(shared).filter_map(|metric| {
            let id = metric["uuid"].as_str()?.to_owned();
            Some((id, metric))
        });
        Ok(all.collect())
    }

    /// Changes with everything that changes the result.
    fn fingerprint(&self, metric: &Value) -> String {
        let mut metric = metric.clone();
        if let Some(metric) = metric.as_object_mut() {
            for name in ["uuid", "name", "goal", "fingerprint", CONVERTED_FROM] {
                metric.remove(name);
            }
        }
        let (experiment, team) = (&self.experiment, self.team());
        let defaults: Vec<&Value> = [
            "default_cuped_enabled",
            "default_cuped_lookback_days",
            "default_sequential_testing_enabled",
            "default_sequential_tuning_parameter",
        ]
        .into_iter()
        .map(|name| &team.settings[name])
        .collect();
        let all = json!([
            metric,
            experiment.start_date,
            experiment.exposure_criteria,
            experiment.stats_config,
            experiment.excluded_variants,
            experiment.only_count_matured_users,
            self.variants,
            defaults,
            team.test_account_filters,
            team.timezone,
        ]);
        let hash = Sha256::digest(all.to_string().as_bytes());
        hash.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The first and the last day, today or that of the end.
    fn days(&self) -> Option<(NaiveDate, NaiveDate)> {
        let timezone = timezone(self);
        let day = |time: DateTime<Utc>| time.with_timezone(&timezone).date_naive();
        let last = self
            .experiment
            .end_date
            .unwrap_or_else(Utc::now)
            .min(Utc::now());
        Some((day(self.experiment.start_date?), day(last)))
    }
}

/// Calculates and stores one day. What is wrong with the metric is stored too, since it
/// would be wrong again; everything else is an error.
async fn calculate(
    context: &Context,
    subject: &mut Subject,
    (id, definition): (&str, &Value),
    fingerprint: &str,
    day: NaiveDate,
) -> Result<(), ApiError> {
    let until = end_of(day, timezone(subject)).min(Utc::now());
    let result = match metric(context, subject, definition, Some(until)).await {
        Ok(mut result) => {
            // Those who ask for a day need neither its query nor everything twice.
            if let Some(result) = result.as_object_mut() {
                for name in ["results", "metric", "hogql", "is_cached", "last_refresh"] {
                    result.remove(name);
                }
            }
            // Breakdowns have values of events.
            Ok(without_nul(result))
        }
        Err(ApiError::Invalid { detail, .. }) => Err(detail.replace('\0', "\u{fffd}")),
        Err(error) => return Err(error),
    };
    sqlx::query(
        "INSERT INTO experiment_results \
         (team_id, experiment_id, metric_uuid, fingerprint, day, query_to, result, error) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         ON CONFLICT (experiment_id, metric_uuid, fingerprint, day) DO UPDATE \
         SET query_to = excluded.query_to, result = excluded.result, error = excluded.error, \
             updated_at = now()",
    )
    .bind(subject.team().id)
    .bind(subject.experiment.id)
    .bind(id)
    .bind(fingerprint)
    .bind(day)
    .bind(until)
    .bind(result.as_ref().ok())
    .bind(result.as_ref().err())
    .execute(&context.postgres)
    .await?;
    Ok(())
}

async fn load(context: &Context, team: TeamId, id: i64) -> Result<Option<Subject>, ApiError> {
    let Some(team) = context.teams.by_id(team).await? else {
        return Ok(None);
    };
    match Subject::load(context, &team, id).await {
        Ok(subject) => Ok(Some(subject)),
        Err(ApiError::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Stores the last whole day of every running experiment.
pub struct Daily;

impl Daily {
    async fn one(context: &Context, team: TeamId, id: i64) -> Result<(), ApiError> {
        let Some(mut subject) = load(context, team, id).await? else {
            return Ok(());
        };
        let Some((first, last)) = subject.days() else {
            return Ok(());
        };
        let timezone = timezone(&subject);
        let today = (Utc::now() - LATE).with_timezone(&timezone).date_naive();
        let whole = today.pred_opt().unwrap_or(today).min(last);
        if whole < first {
            return Ok(());
        }
        // One metric that fails does not hold up the others.
        let mut failed = None;
        for (id, definition) in subject.metrics(&context.postgres).await? {
            // The page says so. An error for each day would say no more.
            if is_legacy(&definition) {
                continue;
            }
            let fingerprint = subject.fingerprint(&definition);
            let is_done: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT FROM experiment_results WHERE experiment_id = $1 \
                 AND metric_uuid = $2 AND fingerprint = $3 AND day = $4 AND query_to >= $5)",
            )
            .bind(subject.experiment.id)
            .bind(&id)
            .bind(&fingerprint)
            .bind(whole)
            .bind(end_of(whole, timezone))
            .fetch_one(&context.postgres)
            .await?;
            if !is_done {
                let metric = (id.as_str(), &definition);
                let done = calculate(context, &mut subject, metric, &fingerprint, whole).await;
                if let Err(error) = done {
                    failed = Some(error);
                }
            }
        }
        Self::tell(context, &subject, whole).await?;
        failed.map_or(Ok(()), Err)
    }

    /// Messages about the day that was just stored, or that waits since an earlier turn.
    async fn tell(context: &Context, subject: &Subject, day: NaiveDate) -> Result<(), ApiError> {
        if subject.experiment.notify_user_ids.is_empty() {
            return Ok(());
        }
        let mut results = Vec::new();
        for (id, definition) in subject.metrics(&context.postgres).await? {
            let result: Option<Option<Value>> = sqlx::query_scalar(
                "SELECT result FROM experiment_results WHERE experiment_id = $1 \
                 AND metric_uuid = $2 AND fingerprint = $3 AND day = $4",
            )
            .bind(subject.experiment.id)
            .bind(&id)
            .bind(subject.fingerprint(&definition))
            .bind(day)
            .fetch_optional(&context.postgres)
            .await?;
            if let Some(result) = result.flatten() {
                let name = definition["name"].as_str().filter(|name| !name.is_empty());
                results.push((id, name.unwrap_or("A metric").to_owned(), result));
            }
        }
        messages::tell(context, subject, &results).await
    }
}

#[async_trait]
impl JobHandler for Daily {
    fn kind(&self) -> &'static str {
        "experiment_results_daily"
    }

    fn every(&self) -> Option<std::time::Duration> {
        Some(std::time::Duration::from_secs(3600))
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
        let running: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT team_id, id FROM experiments WHERE deleted_at IS NULL AND NOT archived \
             AND start_date BETWEEN now() - make_interval(days => $1::int) AND now() \
             AND (end_date IS NULL OR end_date > now() - interval '3 days') ORDER BY id",
        )
        .bind(DAYS)
        .fetch_all(&context.postgres)
        .await
        .map_err(|error| JobError::Retry(ApiError::from(error).to_string()))?;
        let mut failed = 0;
        for (team, id) in running {
            if stop.is_cancelled() {
                return Err(JobError::Retry("the server stops".into()));
            }
            if let Err(error) = Self::one(context, TeamId(team), id).await {
                // The others may work, and in an hour there is another turn.
                tracing::warn!(team, experiment = id, %error, "no results for the last day");
                failed += 1;
            }
        }
        match failed {
            0 => Ok(()),
            _ => Err(JobError::Fatal(format!("{failed} experiments failed"))),
        }
    }
}

/// Calculates all days of a metric.
pub struct Fill;

#[derive(Debug, Deserialize)]
struct Filling {
    run: Uuid,
}

#[derive(sqlx::FromRow)]
struct Run {
    team_id: i64,
    experiment_id: i64,
    metric_uuid: String,
    fingerprint: String,
    last_day: Option<NaiveDate>,
}

impl Fill {
    async fn set(context: &Context, run: Uuid, status: &str) -> Result<(), ApiError> {
        sqlx::query(
            "UPDATE experiment_result_runs SET status = $2 \
             WHERE id = $1 AND status IN ('pending', 'in_progress', 'failed')",
        )
        .bind(run)
        .bind(status)
        .execute(&context.postgres)
        .await?;
        Ok(())
    }

    /// False if the server stops before all is done.
    async fn all(context: &Context, id: Uuid, stop: &CancellationToken) -> Result<bool, ApiError> {
        // One that failed goes on where it was, unless there is a new one.
        let run: Option<Run> = sqlx::query_as(
            "UPDATE experiment_result_runs r SET status = 'in_progress' WHERE id = $1 \
             AND (status IN ('pending', 'in_progress') OR status = 'failed' AND NOT EXISTS (\
                SELECT FROM experiment_result_runs o WHERE o.experiment_id = r.experiment_id \
                AND o.metric_uuid = r.metric_uuid AND o.created_at > r.created_at)) \
             RETURNING team_id, experiment_id, metric_uuid, fingerprint, last_day",
        )
        .bind(id)
        .fetch_optional(&context.postgres)
        .await?;
        let Some(run) = run else {
            return Ok(true);
        };
        let team = TeamId(run.team_id);
        let mut next = run.last_day;
        loop {
            if stop.is_cancelled() {
                return Ok(false);
            }
            // Again for each day: the settings can change meanwhile.
            let found = match load(context, team, run.experiment_id).await? {
                Some(subject) => {
                    let metrics = subject.metrics(&context.postgres).await?;
                    let own = |(id, _): &(String, Value)| *id == run.metric_uuid;
                    metrics.into_iter().find(own).map(|(_, own)| (subject, own))
                }
                None => None,
            };
            let found = found.filter(|(subject, own)| subject.fingerprint(own) == run.fingerprint);
            let Some((mut subject, definition)) = found else {
                Self::set(context, id, "canceled").await?;
                return Ok(true);
            };
            let Some((first, last)) = subject.days() else {
                Self::set(context, id, "canceled").await?;
                return Ok(true);
            };
            let day = match next {
                Some(done) => done.succ_opt().unwrap_or(done),
                None => first,
            };
            if day > last {
                Self::set(context, id, "completed").await?;
                return Ok(true);
            }
            let metric = (run.metric_uuid.as_str(), &definition);
            calculate(context, &mut subject, metric, &run.fingerprint, day).await?;
            let is_active = sqlx::query(
                "UPDATE experiment_result_runs SET last_day = $2 \
                 WHERE id = $1 AND status = 'in_progress'",
            )
            .bind(id)
            .bind(day)
            .execute(&context.postgres)
            .await?;
            if is_active.rows_affected() == 0 {
                return Ok(true);
            }
            next = Some(day);
        }
    }
}

#[async_trait]
impl JobHandler for Fill {
    fn kind(&self) -> &'static str {
        FILL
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
        let Filling { run } =
            serde_json::from_value(payload).map_err(|error| JobError::Fatal(error.to_string()))?;
        match Self::all(context, run, &stop).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(JobError::Retry("the server stops".into())),
            Err(error) => {
                if let Err(error) = Self::set(context, run, "failed").await {
                    tracing::warn!(%run, %error, "the state of a calculation cannot be stored");
                }
                Err(JobError::Retry(error.to_string()))
            }
        }
    }
}

/// A calculation of all days of a metric.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub struct Recalculation {
    id: Uuid,
    experiment_id: i64,
    metric_uuid: String,
    fingerprint: String,
    /// `pending` or `in_progress`.
    status: String,
    created_at: DateTime<Utc>,
}

/// Starts to calculate all days, unless this is happening. Then the second value is true.
pub async fn recalculate(
    context: &Context,
    subject: &Subject,
    metric: &str,
) -> Result<(Recalculation, bool), ApiError> {
    let refused = |detail: &str| ApiError::Invalid {
        code: "invalid_input",
        detail: detail.into(),
        attr: None,
    };
    if subject.experiment.start_date.is_none() {
        let detail = "Cannot recalculate timeseries for experiment that hasn't started";
        return Err(refused(detail));
    }
    let metrics = subject.metrics(&context.postgres).await?;
    let Some((id, definition)) = metrics.iter().find(|(id, _)| id == metric) else {
        let detail = "This metric is not on the experiment. Pick a metric from the \
                      experiment's metrics.";
        return Err(refused(detail));
    };
    let fingerprint = subject.fingerprint(definition);
    let mut db = context.postgres.begin().await?;
    // One at a time.
    sqlx::query("SELECT FROM experiments WHERE id = $1 FOR NO KEY UPDATE")
        .bind(subject.experiment.id)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "UPDATE experiment_result_runs SET status = 'canceled' WHERE experiment_id = $1 \
         AND metric_uuid = $2 AND (status = 'failed' \
         OR status IN ('pending', 'in_progress') AND fingerprint <> $3)",
    )
    .bind(subject.experiment.id)
    .bind(id)
    .bind(&fingerprint)
    .execute(&mut *db)
    .await?;
    let known: Option<Recalculation> = sqlx::query_as(
        "SELECT id, experiment_id, metric_uuid, fingerprint, status, created_at \
         FROM experiment_result_runs WHERE experiment_id = $1 AND metric_uuid = $2 \
         AND status IN ('pending', 'in_progress')",
    )
    .bind(subject.experiment.id)
    .bind(id)
    .fetch_optional(&mut *db)
    .await?;
    if let Some(known) = known {
        db.commit().await?;
        return Ok((known, true));
    }
    sqlx::query(
        "DELETE FROM experiment_results \
         WHERE experiment_id = $1 AND metric_uuid = $2 AND fingerprint = $3",
    )
    .bind(subject.experiment.id)
    .bind(id)
    .bind(&fingerprint)
    .execute(&mut *db)
    .await?;
    let run: Recalculation = sqlx::query_as(
        "INSERT INTO experiment_result_runs (team_id, experiment_id, metric_uuid, fingerprint) \
         VALUES ($1, $2, $3, $4) \
         RETURNING id, experiment_id, metric_uuid, fingerprint, status, created_at",
    )
    .bind(subject.team().id)
    .bind(subject.experiment.id)
    .bind(id)
    .bind(&fingerprint)
    .fetch_one(&mut *db)
    .await?;
    let mut job = NewJob::new(FILL, json!({"run": run.id}));
    job.unique_key = Some(run.id.to_string());
    job.max_attempts = 5;
    context.jobs.enqueue_in(&mut db, job).await?;
    db.commit().await?;
    Ok((run, false))
}

/// The results of a metric, day by day.
#[derive(Debug, Serialize, ToSchema)]
pub struct Timeseries {
    experiment_id: i64,
    metric_uuid: String,
    /// `completed` with a result for every day, `partial` with some, `failed` if all days
    /// that were calculated failed, and `pending` with none.
    status: &'static str,
    /// Each day since the start with the result of all data up to its end, or null.
    #[schema(value_type = Object)]
    timeseries: BTreeMap<NaiveDate, Option<Value>>,
    /// Always `current`: results of other settings are not shown.
    configuration_by_day: BTreeMap<NaiveDate, &'static str>,
    errors: Option<BTreeMap<NaiveDate, String>>,
    computed_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    /// `pending` or `in_progress` while all days are calculated.
    recalculation_status: Option<String>,
    recalculation_created_at: Option<DateTime<Utc>>,
}

pub async fn timeseries(
    context: &Context,
    subject: &Subject,
    metric: &str,
) -> Result<Timeseries, ApiError> {
    let Some((first, last)) = subject.days() else {
        return Err(ApiError::Invalid {
            code: "invalid_input",
            detail: "Experiment has not been started yet".into(),
            attr: None,
        });
    };
    let metrics = subject.metrics(&context.postgres).await?;
    let own = metrics.iter().find(|(id, _)| id == metric);
    let fingerprint = own.map(|(_, definition)| subject.fingerprint(definition));
    let experiment = &subject.experiment;
    type Day = (
        NaiveDate,
        Option<Value>,
        Option<String>,
        DateTime<Utc>,
        DateTime<Utc>,
    );
    let stored: Vec<Day> = sqlx::query_as(
        "SELECT day, result, error, created_at, updated_at FROM experiment_results \
         WHERE experiment_id = $1 AND metric_uuid = $2 AND fingerprint = $3 \
         AND day BETWEEN $4 AND $5 ORDER BY day",
    )
    .bind(experiment.id)
    .bind(metric)
    .bind(&fingerprint)
    .bind(first)
    .bind(last)
    .fetch_all(&context.postgres)
    .await?;
    let run: Option<(String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT status, created_at FROM experiment_result_runs WHERE experiment_id = $1 \
         AND metric_uuid = $2 AND status IN ('pending', 'in_progress')",
    )
    .bind(experiment.id)
    .bind(metric)
    .fetch_optional(&context.postgres)
    .await?;
    let days = first.iter_days().take_while(|day| *day <= last).take(4000);
    let mut timeseries: BTreeMap<NaiveDate, Option<Value>> = days.map(|day| (day, None)).collect();
    let mut errors = BTreeMap::new();
    let mut configuration_by_day = BTreeMap::new();
    let created_at = stored.iter().map(|day| day.3).min();
    let updated_at = stored.iter().map(|day| day.4).max();
    let mut done = 0;
    for (day, result, error, ..) in stored {
        configuration_by_day.insert(day, "current");
        done += usize::from(result.is_some());
        timeseries.insert(day, result);
        errors.extend(error.map(|error| (day, error)));
    }
    let status = match done {
        0 if errors.is_empty() => "pending",
        0 => "failed",
        _ if done == timeseries.len() => "completed",
        _ => "partial",
    };
    let (recalculation_status, recalculation_created_at) = run.unzip();
    Ok(Timeseries {
        experiment_id: experiment.id,
        metric_uuid: metric.to_owned(),
        status,
        timeseries,
        configuration_by_day,
        errors: (!errors.is_empty()).then_some(errors),
        computed_at: updated_at,
        created_at: created_at.unwrap_or(experiment.created_at),
        updated_at: updated_at.unwrap_or(experiment.updated_at),
        recalculation_status,
        recalculation_created_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_end_with_the_clock_of_the_project() {
        let day = |text: &str| text.parse::<NaiveDate>().unwrap();
        for (on, timezone, end) in [
            ("2026-03-28", Tz::UTC, "2026-03-29T00:00:00Z"),
            ("2026-03-29", Tz::Europe__Berlin, "2026-03-29T22:00:00Z"),
            // There is no midnight on this day.
            ("2026-09-05", Tz::America__Santiago, "2026-09-06T04:00:00Z"),
        ] {
            let expected: DateTime<Utc> = end.parse().unwrap();
            assert_eq!(end_of(day(on), timezone), expected, "{on}");
        }
    }
}
