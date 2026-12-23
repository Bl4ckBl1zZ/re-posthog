//! Settings of a team for logs and traces, and its daily limit.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::teams::Team;
use chrono::{NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use utoipa::ToSchema;

/// PostHog's.
const DEFAULT_DAYS: u32 = 14;
const MAX_DAYS: u32 = 3650;

const DISTINCT_ID_KEYS: [&str; 9] = [
    "posthogDistinctId",
    "distinct.id",
    "distinct_id",
    "distinctId",
    "distinctID",
    "posthogDistinctID",
    "posthog_distinct_id",
    "posthog.distinct.id",
    "posthog.distinct_id",
];
const SESSION_ID_KEYS: [&str; 10] = [
    "sessionId",
    "session.id",
    "session_id",
    "sessionID",
    "$session_id",
    "posthogSessionId",
    "posthogSessionID",
    "posthog_session_id",
    "posthog.session.id",
    "posthog.session_id",
];

#[derive(Debug, Default, sqlx::FromRow)]
struct Row {
    retention_days: Option<i32>,
    traces_retention_days: Option<i32>,
    daily_limit_mb: Option<i64>,
    distinct_id_attribute_keys: Vec<String>,
    session_id_attribute_keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct LogsSettings {
    /// For logs that arrive from now on.
    pub retention_days: u32,
    /// The same for spans.
    pub traces_retention_days: u32,
    /// Logs and spans in one day, UTC. More is refused with status 429.
    pub daily_limit_mb: Option<i64>,
    /// Attributes with the distinct id of a person, besides the usual names.
    pub distinct_id_attribute_keys: Vec<String>,
    /// Attributes with the id of a session, besides the usual names.
    pub session_id_attribute_keys: Vec<String>,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct ChangeLogsSettings {
    pub retention_days: Option<u32>,
    pub traces_retention_days: Option<u32>,
    /// `null` removes the limit.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<i64>)]
    pub daily_limit_mb: Option<Option<i64>>,
    pub distinct_id_attribute_keys: Option<Vec<String>>,
    pub session_id_attribute_keys: Option<Vec<String>>,
}

/// Tells null from a missing field.
pub fn given<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
}

pub async fn read(context: &Context, team: &Team) -> Result<LogsSettings, ApiError> {
    Ok(of(&context.postgres, team.id, &team.settings).await?)
}

/// `own` are the settings of the team, which can hold those of PostHog.
pub async fn of(postgres: &PgPool, team: TeamId, own: &Value) -> sqlx::Result<LogsSettings> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT retention_days, traces_retention_days, daily_limit_mb, \
         distinct_id_attribute_keys, session_id_attribute_keys \
         FROM logs_settings WHERE team_id = $1",
    )
    .bind(team)
    .fetch_optional(postgres)
    .await?;
    let row = row.unwrap_or_default();
    let copied = own["logs_settings"]["retention_days"].as_u64();
    let copied = copied.and_then(|days| u32::try_from(days).ok());
    let days = |days: Option<i32>, default: Option<u32>| {
        let days = days.and_then(|days| u32::try_from(days).ok()).or(default);
        days.unwrap_or(DEFAULT_DAYS).clamp(1, MAX_DAYS)
    };
    Ok(LogsSettings {
        retention_days: days(row.retention_days, copied),
        traces_retention_days: days(row.traces_retention_days, None),
        daily_limit_mb: row.daily_limit_mb,
        distinct_id_attribute_keys: row.distinct_id_attribute_keys,
        session_id_attribute_keys: row.session_id_attribute_keys,
    })
}

pub async fn change(
    context: &Context,
    team: &Team,
    change: ChangeLogsSettings,
) -> Result<LogsSettings, ApiError> {
    for (name, days) in [
        ("retention_days", change.retention_days),
        ("traces_retention_days", change.traces_retention_days),
    ] {
        if days.is_some_and(|days| !(1..=MAX_DAYS).contains(&days)) {
            return Err(ApiError::invalid(name, "Use 1 to 3650 days."));
        }
    }
    if change
        .daily_limit_mb
        .flatten()
        .is_some_and(|limit| !(0..=1 << 40).contains(&limit))
    {
        return Err(ApiError::invalid("daily_limit_mb", "This is not a size."));
    }
    for (name, keys) in [
        (
            "distinct_id_attribute_keys",
            &change.distinct_id_attribute_keys,
        ),
        (
            "session_id_attribute_keys",
            &change.session_id_attribute_keys,
        ),
    ] {
        let wrong = |key: &String| key.is_empty() || key.len() > 200 || key.contains('\0');
        let keys = keys.as_deref().unwrap_or_default();
        if keys.len() > 20 || keys.iter().any(wrong) {
            let detail = "Use up to 20 names with up to 200 characters.";
            return Err(ApiError::invalid(name, detail));
        }
    }
    sqlx::query(
        "INSERT INTO logs_settings AS old (team_id, retention_days, traces_retention_days, \
         daily_limit_mb, distinct_id_attribute_keys, session_id_attribute_keys) \
         VALUES ($1, $2, $3, $4, coalesce($5, '{}'), coalesce($6, '{}')) \
         ON CONFLICT (team_id) DO UPDATE SET \
         retention_days = coalesce($2, old.retention_days), \
         traces_retention_days = coalesce($3, old.traces_retention_days), \
         daily_limit_mb = CASE WHEN $7 THEN $4 ELSE old.daily_limit_mb END, \
         distinct_id_attribute_keys = coalesce($5, old.distinct_id_attribute_keys), \
         session_id_attribute_keys = coalesce($6, old.session_id_attribute_keys), \
         updated_at = now()",
    )
    .bind(team.id)
    .bind(change.retention_days.map(i64::from))
    .bind(change.traces_retention_days.map(i64::from))
    .bind(change.daily_limit_mb.flatten())
    .bind(change.distinct_id_attribute_keys)
    .bind(change.session_id_attribute_keys)
    .bind(change.daily_limit_mb.is_some())
    .execute(&context.postgres)
    .await?;
    read(context, team).await
}

impl LogsSettings {
    pub fn distinct_id_keys(&self) -> Vec<String> {
        with(&self.distinct_id_attribute_keys, &DISTINCT_ID_KEYS)
    }

    pub fn session_id_keys(&self) -> Vec<String> {
        with(&self.session_id_attribute_keys, &SESSION_ID_KEYS)
    }
}

fn with(own: &[String], usual: &[&str]) -> Vec<String> {
    let mut keys = own.to_vec();
    keys.extend(usual.iter().map(|key| (*key).to_owned()));
    keys
}

/// How much each team has sent today. Asked now and then, and counted in between, so
/// that a little more than the limit can get in.
#[derive(Default)]
pub struct Usage(Mutex<HashMap<TeamId, Today>>);

#[derive(Clone, Copy)]
struct Today {
    day: NaiveDate,
    checked: Instant,
    limit: Option<u64>,
    used: u64,
}

const CHECK_EVERY: Duration = Duration::from_secs(30);

impl Usage {
    fn known(&self, team: TeamId) -> Option<Today> {
        let teams = self.0.lock().unwrap_or_else(|error| error.into_inner());
        teams.get(&team).copied()
    }

    fn set(&self, team: TeamId, today: Today) {
        let mut teams = self.0.lock().unwrap_or_else(|error| error.into_inner());
        teams.insert(team, today);
    }

    /// Whether `bytes` more are too much. If that cannot be found out, they are not.
    pub async fn is_over(&self, context: &Context, team: &Team, bytes: usize) -> bool {
        let day = Utc::now().date_naive();
        let known = self.known(team.id).filter(|today| today.day == day);
        let today = match known {
            Some(today) if today.checked.elapsed() < CHECK_EVERY => today,
            known => {
                let asked = tokio::time::timeout(Duration::from_secs(2), ask(context, team));
                let asked = asked.await.ok().and_then(Result::ok);
                let used = known.map_or(0, |today| today.used);
                let (limit, stored) = asked.unwrap_or((known.and_then(|today| today.limit), 0));
                let today = Today {
                    day,
                    checked: Instant::now(),
                    limit,
                    // What has not arrived in ClickHouse yet counts too.
                    used: used.max(stored),
                };
                self.set(team.id, today);
                today
            }
        };
        today
            .limit
            .is_some_and(|limit| today.used.saturating_add(bytes as u64) > limit)
    }

    pub fn add(&self, team: TeamId, bytes: usize) {
        let mut teams = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(today) = teams.get_mut(&team) {
            today.used += bytes as u64;
        }
    }
}

async fn ask(context: &Context, team: &Team) -> anyhow::Result<(Option<u64>, u64)> {
    let limit = read(context, team).await?.daily_limit_mb;
    let Some(limit) = limit.and_then(|limit| u64::try_from(limit).ok()) else {
        return Ok((None, 0));
    };
    Ok((
        Some(limit.saturating_mul(1 << 20)),
        used_today(context, team.id).await?,
    ))
}

/// Bytes of logs and spans that arrived today and are stored.
pub async fn used_today(
    context: &Context,
    team: TeamId,
) -> Result<u64, app_core::clickhouse::Error> {
    #[derive(Deserialize)]
    struct Sum {
        used: u64,
    }
    let part = |table: &str| {
        format!(
            "SELECT sum(bytes) AS part FROM {table} WHERE team_id = {{team:Int64}} \
             AND observed_timestamp >= toStartOfDay(now('UTC'))"
        )
    };
    let sql = format!(
        "SELECT sum(part) AS used FROM ({} UNION ALL {})",
        part("logs"),
        part("trace_spans")
    );
    let query = context.clickhouse.statement(sql).param("team", team);
    let query = query
        .setting("output_format_json_quote_64bit_integers", 0)
        .setting("max_threads", 2)
        .timeout(Duration::from_secs(10));
    let rows: Vec<Sum> = query.rows().await?;
    Ok(rows.first().map_or(0, |row| row.used))
}
