//! Checks alerts when they are due.
//!
//! As in PostHog, an alert sends a message at each check that finds the limit crossed, and
//! one when it stops working. When all is well again it sends one only if its settings ask for
//! that, which PostHog cannot do.

use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::event::without_nul;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler, NewJob};
use app_core::query::{Freshness, QueryRequest};
use app_core::teams::Team;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::evaluate::{Outcome, Plan, Settings, round};
use crate::messages::{self, About, Recipient};
use crate::notice::Notice;
use crate::schedule::{self, Schedule};
use crate::shared::{self, Insight, link, retry};

const KIND: &str = "alerts.check";
/// Looked for at once. The others come a minute later.
const BATCH: i64 = 1000;

/// What a check needs to know.
#[derive(Debug, sqlx::FromRow)]
pub struct Alert {
    pub id: Uuid,
    pub team_id: i64,
    pub insight_id: i64,
    pub name: String,
    pub condition: Value,
    pub threshold: Option<Value>,
    pub config: Option<Value>,
    pub detector_config: Option<Value>,
    pub evaluation_delay_intervals: i32,
    pub calculation_interval: String,
    pub schedule_restriction: Option<Value>,
    pub schedule_start_time: Option<String>,
    pub skip_weekend: bool,
    pub enabled: bool,
    pub state: String,
    pub snoozed_until: Option<DateTime<Utc>>,
    pub last_notified_at: Option<DateTime<Utc>>,
    pub next_check_at: DateTime<Utc>,
    pub version: i64,
}

macro_rules! columns {
    () => {
        "id, team_id, insight_id, name, condition, threshold, config, detector_config, \
         evaluation_delay_intervals, calculation_interval, schedule_restriction, \
         schedule_start_time, skip_weekend, enabled, state, snoozed_until, last_notified_at, \
         next_check_at, version"
    };
}
pub(crate) use columns;

impl Alert {
    pub fn title(&self) -> &str {
        match self.name.as_str() {
            "" => "Untitled alert",
            name => name,
        }
    }

    pub fn settings<'a>(&'a self, query: &'a Value) -> Settings<'a> {
        Settings {
            query,
            condition: &self.condition,
            threshold: self.threshold.as_ref(),
            config: self.config.as_ref(),
            detector: self.detector_config.as_ref(),
            delay: self.evaluation_delay_intervals,
        }
    }

    pub fn schedule(&self, team: &Team) -> Schedule<'_> {
        let quiet = self.schedule_restriction.as_ref().map(schedule::windows);
        Schedule {
            alert: self.id,
            interval: &self.calculation_interval,
            zone: schedule::zone(&team.timezone),
            start: self
                .schedule_start_time
                .as_deref()
                .and_then(schedule::minute),
            skip_weekend: self.skip_weekend,
            quiet: quiet.and_then(Result::ok).unwrap_or_default(),
        }
    }

    /// Whether the messages wait. Usually every check that finds something tells of it. With
    /// `once` in the settings only the first one does, until the alert has ended, and then
    /// `cooldown_minutes` can pass before the next message.
    fn is_told(&self, now: DateTime<Utc>) -> bool {
        let config = self.config.as_ref().unwrap_or(&Value::Null);
        if config["once"] != true {
            return false;
        }
        let pause = config["cooldown_minutes"].as_i64().unwrap_or(0);
        let pause = chrono::Duration::minutes(pause.clamp(0, 525_600));
        self.state == "Firing" || self.last_notified_at.is_some_and(|last| last + pause > now)
    }

    /// Whether a message comes when it is over.
    fn tells_end(&self) -> bool {
        let config = self.config.as_ref().unwrap_or(&Value::Null);
        config["notify_on_end"] == true && self.state == "Firing"
    }

    fn is_due(&self, now: DateTime<Utc>) -> bool {
        let is_snoozed = self.snoozed_until.is_some_and(|until| until > now);
        self.enabled && !is_snoozed && self.next_check_at <= now
    }
}

/// Everyone who gets the messages of an alert.
pub async fn recipients(
    pool: &PgPool,
    team: TeamId,
    alert: Uuid,
) -> Result<Vec<Recipient>, sqlx::Error> {
    let users = "SELECT user_id FROM alert_subscribers WHERE alert_id = $1";
    let users: Vec<i64> = sqlx::query_scalar(users)
        .bind(alert)
        .fetch_all(pool)
        .await?;
    let users = shared::members(pool, team, &users).await?;
    let mut all: Vec<_> = users
        .into_iter()
        .map(|(id, email)| Recipient {
            channel: "email".into(),
            name: email,
            user: Some(id),
            destination: None,
            sealed_url: None,
        })
        .collect();
    let destinations: Vec<(Uuid, String, String, String)> = sqlx::query_as(
        "SELECT id, type, host, sealed_url FROM alert_destinations
         WHERE alert_id = $1 AND sealed_url IS NOT NULL ORDER BY created_at, id",
    )
    .bind(alert)
    .fetch_all(pool)
    .await?;
    all.extend(
        destinations
            .into_iter()
            .map(|(id, channel, host, url)| Recipient {
                channel,
                name: host,
                user: None,
                destination: Some(id),
                sealed_url: Some(url),
            }),
    );
    Ok(all)
}

/// The message of an alert. `state` is the new one.
pub fn notice(
    context: &Context,
    alert: &Alert,
    insight: &Insight,
    state: &str,
    mut lines: Vec<String>,
    value: Option<f64>,
    is_test: bool,
) -> Notice {
    let team = TeamId(alert.team_id);
    let title = alert.title();
    let subject = match state {
        "Errored" => format!("Alert \"{title}\" could not be checked"),
        _ if is_test => format!("[Test] Alert \"{title}\""),
        "Not firing" => format!("Alert \"{title}\" has ended"),
        _ => format!("Alert \"{title}\" is firing"),
    };
    let url = link(context, team, &format!("insights/{}", insight.short_id));
    // Alerts on logs have a form of their own.
    let is_on_logs = alert
        .config
        .as_ref()
        .is_some_and(|config| config["logs"].is_object());
    let page = match is_on_logs {
        true => format!("logs/alerts/{}", alert.id),
        false => format!("alerts?alert={}", alert.id),
    };
    let alert_url = link(context, team, &page);
    // The names of PostHog's `$insight_alert_firing`.
    let data = json!({
        "event": match state {
            "Errored" => "$insight_alert_errored",
            "Not firing" => "$insight_alert_resolved",
            _ => "$insight_alert_firing",
        },
        "alert_id": alert.id, "alert_name": alert.name, "alert_url": alert_url,
        "insight_id": insight.short_id, "insight_name": insight.title(), "insight_url": url,
        "project_id": alert.team_id, "state": state, "calculated_value": value,
        "breaches": lines, "is_incomplete": insight.import_loss.is_some(), "is_test": is_test, "timestamp": Utc::now(),
    });
    // Not at the end, where long messages are cut.
    if let Some(warning) = insight.warning(false).filter(|_| state != "Errored") {
        lines.insert(lines.len().min(1), warning);
    }
    Notice {
        subject,
        lines,
        link: (format!("Open {}", insight.title()), url),
        footer: Some(("Change or snooze this alert".into(), alert_url)),
        data,
        ..Notice::default()
    }
}

/// Checks one alert, if it is due when the job runs.
pub fn job(alert: Uuid) -> NewJob {
    let mut job = NewJob::new(KIND, json!({"alert": alert}));
    job.unique_key = Some(alert.to_string());
    job.max_attempts = 3;
    job
}

pub struct FindDue;

#[async_trait]
impl JobHandler for FindDue {
    fn kind(&self) -> &'static str {
        "alerts.find_due"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(60))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let due: Vec<Uuid> = sqlx::query_scalar(
            "SELECT a.id FROM alerts a JOIN insights i ON i.id = a.insight_id
             WHERE a.enabled AND a.next_check_at <= now() AND i.deleted_at IS NULL
                 AND a.team_id IN (SELECT id FROM live_teams)
                 AND (a.snoozed_until IS NULL OR a.snoozed_until <= now())
             ORDER BY a.next_check_at LIMIT $1",
        )
        .bind(BATCH)
        .fetch_all(&context.postgres)
        .await
        .map_err(retry)?;
        for alert in due {
            context.jobs.enqueue(job(alert)).await.map_err(retry)?;
        }
        Ok(())
    }
}

pub struct Check;

#[async_trait]
impl JobHandler for Check {
    fn kind(&self) -> &'static str {
        KIND
    }

    /// Queries of people come first.
    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let id = payload["alert"].as_str().and_then(|id| id.parse().ok());
        check(
            context,
            id.ok_or(JobError::Fatal("no alert in the job".into()))?,
        )
        .await
    }
}

/// The error is for the owner of the alert, or the job tries again.
async fn evaluate(
    context: &Context,
    alert: &Alert,
    insight: &Insight,
) -> Result<Result<Outcome, String>, JobError> {
    let plan = match Plan::new(&alert.settings(&insight.query)) {
        Ok(plan) => plan,
        Err((_, error)) => return Ok(Err(error)),
    };
    let request = QueryRequest {
        query: insight.query.clone(),
        filters_override: plan.filters.clone(),
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    match context.query.run(TeamId(alert.team_id), request).await {
        Ok(answer) => Ok(plan.evaluate(&answer)),
        Err(error @ (ApiError::Unavailable(_) | ApiError::TooManyRequests)) => Err(retry(error)),
        Err(ApiError::Internal(source)) => {
            tracing::warn!(error = %source, alert = %alert.id, "the query of an alert failed");
            Ok(Err("The query of the insight failed.".into()))
        }
        Err(error) => Ok(Err(format!("The query of the insight failed: {error}"))),
    }
}

/// Whether anybody was told that it fires, since it does. Nobody needs the end of something that
/// they have not heard of.
async fn was_told(pool: &PgPool, alert: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT coalesce(last_notified_at > coalesce((SELECT max(created_at) FROM alert_checks
             WHERE alert_id = $1 AND state = 'Not firing'), '-infinity'), false)
         FROM alerts WHERE id = $1",
    )
    .bind(alert)
    .fetch_one(pool)
    .await
}

async fn check(context: &Context, id: Uuid) -> Result<(), JobError> {
    const FIND: &str = concat!("SELECT ", columns!(), " FROM alerts WHERE id = $1");
    let pool = &context.postgres;
    let alert: Option<Alert> = sqlx::query_as(FIND)
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(retry)?;
    let now = Utc::now();
    let Some(alert) = alert.filter(|alert| alert.is_due(now)) else {
        return Ok(());
    };
    let team = context.teams.by_id(TeamId(alert.team_id)).await;
    let Some(team) = team.map_err(retry)? else {
        return Ok(());
    };
    let insight = shared::insight(pool, &team, alert.insight_id).await;
    let Some(insight) = insight.map_err(retry)? else {
        return Ok(());
    };
    let schedule = alert.schedule(&team);
    let next = schedule.next(now, alert.next_check_at);
    if schedule.is_blocked(now) {
        let moved = "UPDATE alerts SET next_check_at = $3, version = version + 1
             WHERE id = $1 AND version = $2";
        let moved = sqlx::query(moved).bind(id).bind(alert.version).bind(next);
        moved.execute(pool).await.map_err(retry)?;
        return Ok(());
    }

    let result = evaluate(context, &alert, &insight).await?;
    let (state, error, outcome) = match result {
        Ok(outcome) if outcome.breaches.is_empty() => ("Not firing", None, outcome),
        Ok(outcome) => ("Firing", None, outcome),
        Err(error) => ("Errored", Some(error), Outcome::default()),
    };
    let lines = match &error {
        Some(error) if alert.state != "Errored" => vec![
            error.clone(),
            "It is tried again at the next check. This message comes only once.".into(),
        ],
        None if state == "Not firing" => {
            match alert.tells_end() && was_told(pool, id).await.map_err(retry)? {
                true => vec![match outcome.value {
                    Some(value) => format!("The value is back to normal ({}).", round(value)),
                    None => "The value is back to normal.".into(),
                }],
                false => vec![],
            }
        }
        None if alert.is_told(now) => vec![],
        _ => outcome.breaches.clone(),
    };
    let to = match lines.is_empty() {
        true => vec![],
        false => recipients(pool, team.id, id).await.map_err(retry)?,
    };

    let mut db = pool.begin().await.map_err(retry)?;
    // Somebody may have changed it, or another worker may have made this check already.
    let taken = sqlx::query(
        "UPDATE alerts SET state = $3, last_checked_at = $4, next_check_at = $5,
             last_notified_at = CASE WHEN $6 THEN $4 ELSE last_notified_at END,
             snoozed_until = NULL, version = version + 1
         WHERE id = $1 AND version = $2",
    )
    .bind(id)
    .bind(alert.version)
    .bind(state)
    .bind(now)
    .bind(next)
    // The end does not count for the pause until the next message.
    .bind(!to.is_empty() && state != "Not firing")
    .execute(&mut *db)
    .await
    .map_err(retry)?;
    if taken.rows_affected() == 0 {
        return Ok(());
    }
    let (index, date) = outcome.triggered.clone().unzip();
    let mut metadata = outcome.metadata.clone();
    if !outcome.breaches.is_empty() {
        let metadata = metadata.get_or_insert_with(|| json!({}));
        metadata["breaches"] = json!(outcome.breaches);
    }
    // Labels come from events. Refused by Postgres, the alert would never fire.
    let metadata = metadata.map(without_nul);
    let error = error.map(|message| json!({"code": "invalid_configuration", "message": message}));
    let check: Uuid = sqlx::query_scalar(
        "INSERT INTO alert_checks (alert_id, created_at, calculated_value, state, condition,
             error, interval, anomaly_scores, triggered_points, triggered_dates,
             triggered_metadata)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING id",
    )
    .bind(id)
    .bind(now)
    .bind(outcome.value)
    .bind(state)
    .bind(&alert.condition)
    .bind(error.map(without_nul))
    .bind(&outcome.interval)
    .bind(outcome.scores.as_ref().map(|scores| json!(scores)))
    .bind(index.map(|index| json!([index])))
    .bind(date.flatten().map(|date| without_nul(json!([date]))))
    .bind(metadata)
    .fetch_one(&mut *db)
    .await
    .map_err(retry)?;
    if !to.is_empty() {
        let notice = notice(
            context,
            &alert,
            &insight,
            state,
            lines,
            outcome.value,
            false,
        );
        let about = About::Check { alert: id, check };
        for to in &to {
            let put = messages::put(&mut db, context, team.id, about, to, &notice).await;
            put.map_err(retry)?;
        }
    }
    db.commit().await.map_err(retry)
}
