//! The API of alerts, with PostHog's paths and shapes.

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use app_core::query::{Freshness, QueryRequest};
use app_core::teams::Team;
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgExecutor, PgPool};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::check::{self, Alert, columns};
use crate::destinations::{self, NewAlertDestination};
use crate::evaluate::{Plan, Problem, Scored, Settings};
use crate::messages::{self, About};
use crate::schedule;
use crate::shared::{
    self, Input, Insight, Page, Params, QueryOf, Range, access, log_change, user_json,
};

pub const TAG: &str = "alerts";
const MAX_ALERTS: i64 = 1000;
const LOG: &str = "AlertConfiguration";

/// `null` is something else than leaving it out.
pub fn given<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
}

/// PostHog has numbers here. The app only knows the UUIDs of other people.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum UserRef {
    Id(i64),
    Uuid(Uuid),
}

/// A new alert, or a change of one. What is absent stays as it is.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct AlertInput {
    /// Id of the insight. Needed for a new alert.
    insight: Option<i64>,
    name: Option<String>,
    /// Ids or UUIDs of users who get an e-mail. Needed for a new alert, but can be empty.
    #[schema(value_type = Option<Vec<Value>>)]
    subscribed_users: Option<Vec<UserRef>>,
    /// `{"configuration": {"type": "absolute" | "percentage", "bounds": {"lower", "upper"}}}`
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Object>)]
    threshold: Option<Option<Value>>,
    /// `{"type": "absolute_value" | "relative_increase" | "relative_decrease"}`
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Object>)]
    condition: Option<Option<Value>>,
    /// `TrendsAlertConfig`, `HogQLAlertConfig` or `FunnelsAlertConfig`, by its `type`.
    /// With `"once": true` only the first check that fires sends messages, until the alert has
    /// ended, and the next one not before `cooldown_minutes`. With `"notify_on_end": true` one
    /// more message comes when it has ended.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Object>)]
    config: Option<Option<Value>>,
    /// Finds unusual values instead of comparing with limits: `{"type": "zscore" | "mad" |
    /// "iqr", "threshold", "window", "preprocessing": {"diffs_n", "smooth_n"}}`.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Object>)]
    detector_config: Option<Option<Value>>,
    /// Complete periods to leave out, 0 to 100.
    evaluation_delay_intervals: Option<i32>,
    /// `real_time`, `every_15_minutes`, `hourly`, `daily`, `weekly` or `monthly`.
    calculation_interval: Option<String>,
    /// `HH:MM` in the time zone of the project.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    schedule_start_time: Option<Option<String>>,
    /// Quiet times: `{"blocked_windows": [{"start": "22:00", "end": "07:00"}]}`
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Object>)]
    schedule_restriction: Option<Option<Value>>,
    skip_weekend: Option<bool>,
    enabled: Option<bool>,
    /// A time, or how long from now, such as `2h`, `1d` or `1w`. Null ends it.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    snoozed_until: Option<Option<String>>,
    /// Only for a new alert: chats and webhooks that it has from the start.
    destinations: Option<Vec<NewAlertDestination>>,
}

/// An alert, in the format of PostHog's API.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct AlertConfiguration {
    id: Uuid,
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    created_at: DateTime<Utc>,
    #[schema(value_type = Object)]
    insight: Value,
    insight_short_id: String,
    insight_display_name: String,
    destination_count: i64,
    name: String,
    #[schema(value_type = Vec<Object>)]
    subscribed_users: Value,
    #[schema(value_type = Option<Object>)]
    threshold: Option<Value>,
    #[schema(value_type = Object)]
    condition: Value,
    /// `Firing`, `Not firing`, `Errored` or `Snoozed`.
    state: String,
    enabled: bool,
    last_notified_at: Option<DateTime<Utc>>,
    last_checked_at: Option<DateTime<Utc>>,
    next_check_at: Option<DateTime<Utc>>,
    schedule_start_time: Option<String>,
    #[schema(value_type = Option<Object>)]
    config: Option<Value>,
    #[schema(value_type = Option<Object>)]
    detector_config: Option<Value>,
    evaluation_delay_intervals: i32,
    calculation_interval: String,
    snoozed_until: Option<DateTime<Utc>>,
    skip_weekend: bool,
    #[schema(value_type = Option<Object>)]
    schedule_restriction: Option<Value>,
    last_value: Option<f64>,
    /// Why an alert that was moved from PostHog is off, and what to do.
    moved_note: Option<String>,
    /// The latest first. Only for a single alert.
    #[sqlx(skip)]
    checks: Vec<AlertCheck>,
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    checks_total: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct AlertCheck {
    id: Uuid,
    created_at: DateTime<Utc>,
    calculated_value: Option<f64>,
    state: String,
    #[schema(value_type = Option<Object>)]
    error: Option<Value>,
    /// Whether anybody got a message about it.
    targets_notified: bool,
    #[schema(value_type = Option<Vec<f64>>)]
    anomaly_scores: Option<Value>,
    #[schema(value_type = Option<Vec<i64>>)]
    triggered_points: Option<Value>,
    #[schema(value_type = Option<Vec<String>>)]
    triggered_dates: Option<Value>,
    interval: Option<String>,
    #[schema(value_type = Option<Object>)]
    triggered_metadata: Option<Value>,
    notification_sent_at: Option<DateTime<Utc>>,
    /// Each with `channel`, `target`, `status`, `at`, `error` and `display_label`. Unlike in
    /// PostHog, those that failed are here too.
    #[schema(value_type = Vec<Object>)]
    deliveries: Value,
}

macro_rules! select {
    ($end:literal) => {
        concat!(
            "SELECT a.id, a.created_at, a.name, a.threshold, a.condition, a.state, a.enabled,
                 a.last_notified_at, a.last_checked_at,
                 CASE WHEN a.enabled THEN a.next_check_at END AS next_check_at,
                 a.schedule_start_time, a.config, a.detector_config, a.evaluation_delay_intervals,
                 a.calculation_interval, a.snoozed_until, a.skip_weekend, a.schedule_restriction,
                 a.moved_note,
                 i.short_id AS insight_short_id,
                 coalesce(nullif(i.name, ''), 'Untitled insight') AS insight_display_name,
                 jsonb_build_object('id', i.id, 'short_id', i.short_id, 'name', i.name,
                     'derived_name', NULL, 'description', i.description, 'favorited', i.favorited,
                     'tags', i.tags, 'deleted', false, 'saved', true, 'import_loss', ",
            app_core::import_loss!("i"),
            ") AS insight,
                 (SELECT count(*) FROM alert_destinations d WHERE d.alert_id = a.id)
                     AS destination_count,
                 (SELECT calculated_value FROM alert_checks c WHERE c.alert_id = a.id
                  ORDER BY c.created_at DESC LIMIT 1) AS last_value,
                 coalesce((SELECT jsonb_agg(jsonb_build_object('id', u.id, 'uuid', u.uuid,
                         'distinct_id', u.uuid, 'first_name', u.name, 'last_name', '',
                         'email', u.email) ORDER BY u.id)
                     FROM alert_subscribers s JOIN users u ON u.id = s.user_id
                     WHERE s.alert_id = a.id), '[]') AS subscribed_users, ",
            user_json!("a.created_by"),
            " AS created_by
             FROM alerts a JOIN insights i ON i.id = a.insight_id AND i.deleted_at IS NULL ",
            $end
        )
    };
}

async fn show(
    pool: &PgPool,
    team: TeamId,
    id: Uuid,
    query: &ChecksQuery,
) -> Result<AlertConfiguration, ApiError> {
    const FIND: &str = select!("WHERE a.team_id = $1 AND a.id = $2");
    let found: Option<AlertConfiguration> = sqlx::query_as(FIND)
        .bind(team)
        .bind(id)
        .fetch_optional(pool)
        .await?;
    let mut alert = found.ok_or(ApiError::NotFound)?;
    let time = |attr: &str, text: &Option<String>| match text {
        None => Ok(None),
        Some(text) => match relative(text, false) {
            None => Err(ApiError::invalid(attr, "It is not a time.")),
            some => Ok(some),
        },
    };
    let from = time("checks_date_from", &query.checks_date_from)?;
    let to = time("checks_date_to", &query.checks_date_to)?;
    let has_dates = from.is_some() || to.is_some();
    let limit = query
        .checks_limit
        .unwrap_or(if has_dates { 500 } else { 5 });
    alert.checks_total = Some(
        sqlx::query_scalar(
            "SELECT count(*) FROM alert_checks WHERE alert_id = $1
                 AND ($2::timestamptz IS NULL OR created_at >= $2)
                 AND ($3::timestamptz IS NULL OR created_at <= $3)",
        )
        .bind(id)
        .bind(from)
        .bind(to)
        .fetch_one(pool)
        .await?,
    );
    alert.checks = sqlx::query_as(
        "SELECT c.id, c.created_at, calculated_value, c.state, c.error, c.anomaly_scores,
             c.triggered_points, c.triggered_dates, c.interval, c.triggered_metadata,
             m.sent_at AS notification_sent_at, coalesce(m.sent, false) AS targets_notified,
             coalesce(m.deliveries, '[]') AS deliveries
         FROM alert_checks c LEFT JOIN LATERAL (
             SELECT min(finished_at) FILTER (WHERE state = 'sent') AS sent_at,
                 bool_or(state = 'sent') AS sent,
                 jsonb_agg(jsonb_build_object(
                     'channel', CASE channel WHEN 'email' THEN 'email' ELSE 'hog_function' END,
                     'target', recipient, 'target_id', destination_id,
                     'template', CASE WHEN channel <> 'email' THEN channel END,
                     'status', CASE state WHEN 'sent' THEN 'accepted' ELSE state END,
                     'at', finished_at, 'error', error,
                     'display_label', CASE channel WHEN 'email' THEN 'Email' WHEN 'slack' THEN
                         'Slack' WHEN 'discord' THEN 'Discord' WHEN 'teams' THEN 'Teams'
                         ELSE 'Webhook' END || ': ' || recipient) ORDER BY created_at, id)
                     AS deliveries
             FROM outgoing_messages WHERE check_id = c.id) m ON true
         WHERE c.alert_id = $1 AND ($2::timestamptz IS NULL OR c.created_at >= $2)
             AND ($3::timestamptz IS NULL OR c.created_at <= $3)
         ORDER BY c.created_at DESC, c.id LIMIT $4 OFFSET $5",
    )
    .bind(id)
    .bind(from)
    .bind(to)
    .bind(limit.clamp(1, 500))
    .bind(query.checks_offset.unwrap_or(0).max(0))
    .fetch_all(pool)
    .await?;
    Ok(alert)
}

/// Fails if the alert is not one of this environment.
pub async fn find(context: &Context, team: &Team, id: Uuid) -> Result<Alert, ApiError> {
    const FIND: &str = concat!(
        "SELECT ",
        columns!(),
        " FROM alerts WHERE id = $1 AND team_id = $2"
    );
    let found = sqlx::query_as(FIND)
        .bind(id)
        .bind(team.id)
        .fetch_optional(&context.postgres);
    found.await?.ok_or(ApiError::NotFound)
}

/// The same, and nobody else changes it until the transaction ends.
pub async fn lock(db: &mut PgConnection, team: TeamId, id: Uuid) -> Result<Alert, ApiError> {
    const FIND: &str = concat!(
        "SELECT ",
        columns!(),
        " FROM alerts WHERE id = $1 AND team_id = $2 FOR UPDATE"
    );
    let found = sqlx::query_as(FIND).bind(id).bind(team).fetch_optional(db);
    found.await?.ok_or(ApiError::NotFound)
}

/// `2h` is two hours from now, or ago. Otherwise a time as in ISO 8601.
fn relative(text: &str, is_future: bool) -> Option<DateTime<Utc>> {
    let text = text.trim();
    let short = text.trim_start_matches(['-', '+']);
    if let Some((count, unit)) = short
        .char_indices()
        .next_back()
        .map(|(at, _)| short.split_at(at))
        && let Ok(count) = count.parse::<u32>()
    {
        let one = match unit {
            "h" => Duration::hours(1),
            "d" => Duration::days(1),
            "w" => Duration::weeks(1),
            "m" => Duration::days(30),
            _ => return None,
        };
        if count > 10_000 {
            return None;
        }
        let length = one * i32::try_from(count).ok()?;
        let now = Utc::now();
        return Some(if is_future {
            now + length
        } else {
            now - length
        });
    }
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Some(time.to_utc());
    }
    let day = text.parse::<chrono::NaiveDate>().ok()?;
    Some(day.and_time(chrono::NaiveTime::MIN).and_utc())
}

fn problem((attr, detail): Problem) -> ApiError {
    ApiError::invalid(attr, detail)
}

/// Lays the input over an alert. Returns whether it has to be judged again.
fn apply(alert: &mut Alert, input: &AlertInput) -> Result<bool, ApiError> {
    let before = (
        alert.condition.clone(),
        alert.threshold.clone(),
        alert.config.clone(),
        alert.detector_config.clone(),
        alert.evaluation_delay_intervals,
        alert.insight_id,
    );
    if let Some(insight) = input.insight {
        alert.insight_id = insight;
    }
    if let Some(name) = &input.name {
        if name.chars().count() > 255 {
            return Err(ApiError::invalid("name", "At most 255 characters."));
        }
        alert.name = name.trim().to_owned();
    }
    if let Some(condition) = &input.condition {
        alert.condition = condition.clone().unwrap_or(json!({}));
    }
    if let Some(threshold) = &input.threshold {
        let threshold = threshold.as_ref();
        let threshold = threshold.filter(|threshold| threshold.get("configuration").is_some());
        alert.threshold = threshold.map(|threshold| {
            let old = alert.threshold.as_ref();
            let kept = |name: &str, new: Value| old.map_or(new, |old| old[name].clone());
            json!({
                "id": kept("id", json!(Uuid::new_v4())),
                "created_at": kept("created_at", json!(Utc::now())),
                "name": threshold["name"].as_str().unwrap_or_default(),
                "configuration": threshold["configuration"],
            })
        });
    }
    if let Some(config) = &input.config {
        alert.config.clone_from(config);
    }
    if let Some(detector) = &input.detector_config {
        alert.detector_config.clone_from(detector);
    }
    if let Some(delay) = input.evaluation_delay_intervals {
        if !(0..=100).contains(&delay) {
            let attr = "evaluation_delay_intervals";
            return Err(ApiError::invalid(attr, "Must be between 0 and 100."));
        }
        alert.evaluation_delay_intervals = delay;
    }
    if let Some(interval) = &input.calculation_interval {
        if !schedule::INTERVALS.contains(&interval.as_str()) {
            let detail = format!("\"{interval}\" is not a valid choice.");
            return Err(ApiError::invalid("calculation_interval", detail));
        }
        alert.calculation_interval.clone_from(interval);
    }
    if let Some(start) = &input.schedule_start_time {
        alert.schedule_start_time = match start {
            None => None,
            Some(start) => {
                let minute = schedule::minute(start);
                let detail = "It must be a time as HH:MM.";
                let error = || ApiError::invalid("schedule_start_time", detail);
                Some(schedule::clock(minute.ok_or_else(error)?))
            }
        };
    }
    if let Some(restriction) = &input.schedule_restriction {
        let windows = schedule::windows(restriction.as_ref().unwrap_or(&Value::Null));
        let windows =
            windows.map_err(|detail| ApiError::invalid("schedule_restriction", detail))?;
        alert.schedule_restriction = schedule::restriction(&windows);
    }
    if let Some(skip) = input.skip_weekend {
        alert.skip_weekend = skip;
    }
    if let Some(enabled) = input.enabled {
        alert.enabled = enabled;
    }
    let after = (
        alert.condition.clone(),
        alert.threshold.clone(),
        alert.config.clone(),
        alert.detector_config.clone(),
        alert.evaluation_delay_intervals,
        alert.insight_id,
    );
    // The name of a threshold changes nothing, but checking again is harmless.
    Ok(before != after)
}

/// Who gets e-mails. All of them must be able to see the project.
async fn subscribe(
    db: &mut PgConnection,
    team: TeamId,
    alert: Uuid,
    users: &[UserRef],
) -> Result<(), ApiError> {
    if users.len() > 100 {
        let detail = "At most 100 people can get an alert.";
        return Err(ApiError::invalid("subscribed_users", detail));
    }
    let id = |user: &UserRef| match user {
        UserRef::Id(id) => Some(*id),
        UserRef::Uuid(_) => None,
    };
    let uuid = |user: &UserRef| match user {
        UserRef::Id(_) => None,
        UserRef::Uuid(uuid) => Some(*uuid),
    };
    let mut uuids: Vec<Uuid> = users.iter().filter_map(uuid).collect();
    uuids.sort_unstable();
    uuids.dedup();
    let mut users: Vec<i64> = users.iter().filter_map(id).collect();
    let found: Vec<i64> = sqlx::query_scalar("SELECT id FROM users WHERE uuid = ANY($1)")
        .bind(&uuids)
        .fetch_all(&mut *db)
        .await?;
    // One that is missing is refused below, like one of another organisation.
    let is_missing = found.len() < uuids.len();
    users.extend(found);
    users.sort_unstable();
    users.dedup();
    let current = "SELECT user_id FROM alert_subscribers WHERE alert_id = $1";
    let current: Vec<i64> = sqlx::query_scalar(current)
        .bind(alert)
        .fetch_all(&mut *db)
        .await?;
    // Somebody who has left can stay in the list, or nobody could change the others.
    let new: Vec<i64> = users
        .iter()
        .copied()
        .filter(|id| !current.contains(id))
        .collect();
    if is_missing || shared::members(&mut *db, team, &new).await?.len() != new.len() {
        let detail = "User does not belong to the same organization as the alert's team.";
        return Err(ApiError::invalid("subscribed_users", detail));
    }
    sqlx::query("DELETE FROM alert_subscribers WHERE alert_id = $1 AND user_id <> ALL($2)")
        .bind(alert)
        .bind(&users)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "INSERT INTO alert_subscribers (alert_id, user_id) SELECT $1, unnest($2::bigint[])
         ON CONFLICT DO NOTHING",
    )
    .bind(alert)
    .bind(&new)
    .execute(db)
    .await?;
    Ok(())
}

async fn plan(
    db: impl PgExecutor<'_>,
    access: &TeamAccess,
    alert: &Alert,
) -> Result<Insight, ApiError> {
    let insight = shared::insight(db, &access.team, alert.insight_id).await?;
    let missing = || ApiError::invalid("insight", "This insight does not exist.");
    let insight = insight.ok_or_else(missing)?;
    Plan::new(&alert.settings(&insight.query)).map_err(problem)?;
    Ok(insight)
}

async fn store(db: &mut PgConnection, alert: &Alert) -> Result<(), ApiError> {
    sqlx::query(
        "UPDATE alerts SET insight_id = $2, name = $3, condition = $4, threshold = $5,
             config = $6, detector_config = $7, evaluation_delay_intervals = $8,
             calculation_interval = $9, schedule_restriction = $10, schedule_start_time = $11,
             skip_weekend = $12, enabled = $13, state = $14, snoozed_until = $15,
             next_check_at = $16, version = version + 1,
             moved_note = CASE WHEN $13 THEN NULL ELSE moved_note END
         WHERE id = $1",
    )
    .bind(alert.id)
    .bind(alert.insight_id)
    .bind(&alert.name)
    .bind(&alert.condition)
    .bind(&alert.threshold)
    .bind(&alert.config)
    .bind(&alert.detector_config)
    .bind(alert.evaluation_delay_intervals)
    .bind(&alert.calculation_interval)
    .bind(&alert.schedule_restriction)
    .bind(&alert.schedule_start_time)
    .bind(alert.skip_weekend)
    .bind(alert.enabled)
    .bind(&alert.state)
    .bind(alert.snoozed_until)
    .bind(alert.next_check_at)
    .execute(db)
    .await?;
    Ok(())
}

fn snooze(alert: &mut Alert, until: Option<&str>) -> Result<(), ApiError> {
    let Some(until) = until else {
        alert.snoozed_until = None;
        if alert.state == "Snoozed" {
            alert.state = "Not firing".into();
        }
        return Ok(());
    };
    let time = relative(until, true).filter(|time| *time > Utc::now());
    let detail = "It must be a time to come, or a length such as 2h or 1d.";
    alert.snoozed_until = Some(time.ok_or(ApiError::invalid("snoozed_until", detail))?);
    alert.state = "Snoozed".into();
    Ok(())
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    /// Only alerts on the insight with this id.
    insight: Option<i64>,
    insight_id: Option<i64>,
    /// Only alerts on the insights of the dashboard with this id.
    dashboard: Option<i64>,
    /// Name of the alert or of its insight.
    search: Option<String>,
    /// UUID of the person who made it.
    created_by: Option<Uuid>,
    /// `name`, `last_checked_at`, `last_notified_at` or `created_at`, with `-` in front from
    /// the last to the first. If absent, those that fire come first, then the newest.
    order: Option<String>,
}

const ORDERS: [&str; 4] = ["name", "last_checked_at", "last_notified_at", "created_at"];

#[utoipa::path(get, path = "/api/projects/{project_id}/alerts/", tag = TAG,
    operation_id = "listAlerts", params(("project_id" = i64, Path), ListQuery),
    responses((status = 200, body = Page<AlertConfiguration>), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ListQuery>,
) -> Result<Json<Page<AlertConfiguration>>, ApiError> {
    let access = access(&context, &headers, team, Scope::read("alert")).await?;
    let range = Range::new(query.limit, query.offset)?;
    let insight = query.insight.or(query.insight_id);
    let search = query.search.unwrap_or_default().trim().to_lowercase();
    if search.contains('\0') {
        return Err(ApiError::invalid("search", "Must not contain NUL."));
    }
    let order = query.order.unwrap_or_default();
    if !order.is_empty() && !ORDERS.contains(&order.strip_prefix('-').unwrap_or(&order)) {
        let detail = format!("Must be one of {}.", ORDERS.join(", "));
        return Err(ApiError::invalid("order", detail));
    }
    macro_rules! matching {
        () => {
            "WHERE a.team_id = $1 AND ($2::bigint IS NULL OR a.insight_id = $2)
                 AND ($3 = '' OR strpos(lower(a.name), $3) > 0 OR strpos(lower(i.name), $3) > 0)
                 AND ($4::uuid IS NULL
                     OR a.created_by = (SELECT id FROM users WHERE uuid = $4))
                 AND ($5::bigint IS NULL OR a.insight_id IN
                     (SELECT insight_id FROM dashboard_tiles WHERE dashboard_id = $5))"
        };
    }
    const COUNT: &str = concat!(
        "SELECT count(*) FROM alerts a
         JOIN insights i ON i.id = a.insight_id AND i.deleted_at IS NULL ",
        matching!()
    );
    let count = sqlx::query_scalar(COUNT)
        .bind(access.team.id)
        .bind(insight)
        .bind(&search)
        .bind(query.created_by)
        .bind(query.dashboard)
        .fetch_one(&context.postgres)
        .await?;
    const LIST: &str = concat!(
        select!(""),
        matching!(),
        " ORDER BY CASE WHEN $6 = '' THEN a.enabled AND a.state = 'Firing' END DESC,
              CASE $6 WHEN 'name' THEN lower(a.name) END,
              CASE $6 WHEN '-name' THEN lower(a.name) END DESC,
              CASE $6 WHEN 'last_checked_at' THEN a.last_checked_at
                  WHEN 'last_notified_at' THEN a.last_notified_at
                  WHEN 'created_at' THEN a.created_at END NULLS LAST,
              CASE $6 WHEN '-last_checked_at' THEN a.last_checked_at
                  WHEN '-last_notified_at' THEN a.last_notified_at END DESC NULLS LAST,
              a.created_at DESC, a.id LIMIT $7 OFFSET $8"
    );
    let results = sqlx::query_as(LIST)
        .bind(access.team.id)
        .bind(insight)
        .bind(&search)
        .bind(query.created_by)
        .bind(query.dashboard)
        .bind(&order)
        .bind(range.limit)
        .bind(range.offset)
        .fetch_all(&context.postgres)
        .await?;
    Ok(Json(range.page(&context, &uri, count, results)))
}

#[utoipa::path(post, path = "/api/projects/{project_id}/alerts/", tag = TAG,
    operation_id = "createAlert", params(("project_id" = i64, Path)), request_body = AlertInput,
    responses((status = 201, body = AlertConfiguration), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn create(
    State(context): State<Context>,
    headers: HeaderMap,
    Params(team): Params<i64>,
    Input(input): Input<AlertInput>,
) -> Result<(StatusCode, Json<AlertConfiguration>), ApiError> {
    let access = access(&context, &headers, team, Scope::write("alert")).await?;
    let required = |attr| ApiError::invalid(attr, "This field is required.");
    let insight = input.insight.ok_or_else(|| required("insight"))?;
    let users = input.subscribed_users.as_ref();
    let users = users.ok_or_else(|| required("subscribed_users"))?;
    let now = Utc::now();
    let mut alert = Alert {
        id: Uuid::new_v4(),
        team_id: access.team.id.0,
        insight_id: insight,
        name: String::new(),
        condition: json!({"type": "absolute_value"}),
        threshold: None,
        config: None,
        detector_config: None,
        evaluation_delay_intervals: 0,
        calculation_interval: "daily".into(),
        schedule_restriction: None,
        schedule_start_time: None,
        skip_weekend: false,
        enabled: true,
        state: "Not firing".into(),
        snoozed_until: None,
        last_notified_at: None,
        next_check_at: now,
        version: 1,
    };
    apply(&mut alert, &input)?;
    if let Some(Some(until)) = &input.snoozed_until {
        snooze(&mut alert, Some(until))?;
    }
    plan(&context.postgres, &access, &alert).await?;
    // Someone who chose a time does not want a first check before it.
    if alert.schedule_start_time.is_some() {
        alert.next_check_at = alert.schedule(&access.team).next(now, now);
    }
    let pool = &context.postgres;
    let mut db = pool.begin().await?;
    let count = "SELECT count(*) FROM alerts WHERE team_id = $1";
    let count: i64 = sqlx::query_scalar(count)
        .bind(access.team.id)
        .fetch_one(&mut *db)
        .await?;
    if count >= MAX_ALERTS {
        let detail = format!("A project has at most {MAX_ALERTS} alerts.");
        return Err(ApiError::invalid("alert", detail));
    }
    sqlx::query("INSERT INTO alerts (id, team_id, insight_id, created_by) VALUES ($1, $2, $3, $4)")
        .bind(alert.id)
        .bind(access.team.id)
        .bind(alert.insight_id)
        .bind(access.user_id)
        .execute(&mut *db)
        .await?;
    store(&mut db, &alert).await?;
    subscribe(&mut db, access.team.id, alert.id, users).await?;
    for new in input.destinations.iter().flatten() {
        destinations::add(&mut db, &context, &access, alert.id, new).await?;
    }
    // Otherwise the first check would come up to a minute later.
    if alert.enabled && alert.next_check_at <= now {
        context
            .jobs
            .enqueue_in(&mut db, check::job(alert.id))
            .await?;
    }
    let item = alert.id.to_string();
    log_change(&mut db, &access, LOG, &item, "created", &alert.name).await?;
    db.commit().await?;
    let shown = show(pool, access.team.id, alert.id, &ChecksQuery::default()).await?;
    Ok((StatusCode::CREATED, Json(shown)))
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ChecksQuery {
    /// A time, or how long ago, such as `-24h` or `-7d`.
    checks_date_from: Option<String>,
    checks_date_to: Option<String>,
    /// 5 if not given, or 500 with a date. At most 500.
    checks_limit: Option<i64>,
    checks_offset: Option<i64>,
}

/// With the latest checks.
#[utoipa::path(get, path = "/api/projects/{project_id}/alerts/{id}/", tag = TAG,
    operation_id = "getAlert",
    params(("project_id" = i64, Path), ("id" = Uuid, Path), ChecksQuery),
    responses((status = 200, body = AlertConfiguration), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn get(
    State(context): State<Context>,
    headers: HeaderMap,
    Params((team, id)): Params<(i64, Uuid)>,
    QueryOf(query): QueryOf<ChecksQuery>,
) -> Result<Json<AlertConfiguration>, ApiError> {
    let access = access(&context, &headers, team, Scope::read("alert")).await?;
    let alert = show(&context.postgres, access.team.id, id, &query).await?;
    Ok(Json(alert))
}

#[utoipa::path(patch, path = "/api/projects/{project_id}/alerts/{id}/", tag = TAG,
    operation_id = "updateAlert", params(("project_id" = i64, Path), ("id" = Uuid, Path)),
    request_body = AlertInput,
    responses((status = 200, body = AlertConfiguration), (status = 400, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn update(
    State(context): State<Context>,
    headers: HeaderMap,
    Params((team, id)): Params<(i64, Uuid)>,
    Input(input): Input<AlertInput>,
) -> Result<Json<AlertConfiguration>, ApiError> {
    let access = access(&context, &headers, team, Scope::write("alert")).await?;
    if input.destinations.is_some() {
        let detail = "Add and remove them one by one below the path of the alert.";
        return Err(ApiError::invalid("destinations", detail));
    }
    let pool = &context.postgres;
    let mut db = pool.begin().await?;
    let mut alert = lock(&mut db, access.team.id, id).await?;
    let was_enabled = alert.enabled;
    let timing = |alert: &Alert| {
        (
            alert.calculation_interval.clone(),
            alert.schedule_start_time.clone(),
            alert.schedule_restriction.clone(),
            alert.skip_weekend,
        )
    };
    let times = timing(&alert);
    let is_other = apply(&mut alert, &input)?;
    let is_enabled_now = alert.enabled && !was_enabled;
    if is_other || is_enabled_now {
        // An alert that broke can still be renamed, snoozed or turned off.
        plan(&mut *db, &access, &alert).await?;
    }
    let now = Utc::now();
    if is_other || is_enabled_now {
        if alert.state != "Snoozed" {
            alert.state = "Not firing".into();
        }
        alert.next_check_at = now;
    }
    if timing(&alert) != times {
        alert.next_check_at = alert.schedule(&access.team).next(now, now);
    }
    if let Some(until) = &input.snoozed_until {
        snooze(&mut alert, until.as_deref())?;
    }
    if !alert.enabled {
        alert.state = "Not firing".into();
        alert.snoozed_until = None;
    }
    store(&mut db, &alert).await?;
    if input.snoozed_until.is_some() {
        // As in PostHog, so that the history shows it.
        sqlx::query("INSERT INTO alert_checks (alert_id, state, condition) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(&alert.state)
            .bind(&alert.condition)
            .execute(&mut *db)
            .await?;
    }
    if let Some(users) = &input.subscribed_users {
        subscribe(&mut db, access.team.id, id, users).await?;
    }
    if alert.enabled && alert.next_check_at == now {
        context.jobs.enqueue_in(&mut db, check::job(id)).await?;
    }
    log_change(
        &mut db,
        &access,
        LOG,
        &id.to_string(),
        "updated",
        &alert.name,
    )
    .await?;
    db.commit().await?;
    let shown = show(pool, access.team.id, id, &ChecksQuery::default()).await?;
    Ok(Json(shown))
}

/// Also deletes its history.
#[utoipa::path(delete, path = "/api/projects/{project_id}/alerts/{id}/", tag = TAG,
    operation_id = "deleteAlert", params(("project_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 204), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn delete(
    State(context): State<Context>,
    headers: HeaderMap,
    Params((team, id)): Params<(i64, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, Scope::write("alert")).await?;
    let mut db = context.postgres.begin().await?;
    let alert = lock(&mut db, access.team.id, id).await?;
    sqlx::query("DELETE FROM alerts WHERE id = $1")
        .bind(id)
        .execute(&mut *db)
        .await?;
    log_change(
        &mut db,
        &access,
        LOG,
        &id.to_string(),
        "deleted",
        &alert.name,
    )
    .await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AlertTest {
    destination_count: usize,
    email_recipient_count: usize,
    failed_delivery_channels: Vec<&'static str>,
}

/// Sends a message to everyone who would get one.
#[utoipa::path(post, path = "/api/projects/{project_id}/alerts/{id}/test-delivery/", tag = TAG,
    operation_id = "testAlert", params(("project_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 202, body = AlertTest), (status = 404, body = ErrorBody),
        (status = 409, description = "Nobody gets this alert", body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, description = "The server cannot send e-mail", body = ErrorBody)))]
pub async fn test_delivery(
    State(context): State<Context>,
    headers: HeaderMap,
    Params((team, id)): Params<(i64, Uuid)>,
) -> Result<(StatusCode, Json<AlertTest>), ApiError> {
    let access = access(&context, &headers, team, Scope::write("alert")).await?;
    let (pool, team) = (&context.postgres, access.team.id);
    let alert = find(&context, &access.team, id).await?;
    let insight = shared::insight(pool, &access.team, alert.insight_id).await?;
    let insight = insight.ok_or(ApiError::NotFound)?;
    let mut to = check::recipients(pool, team, id).await?;
    if to.is_empty() {
        let detail = "Add an email recipient or active destination before sending a test.";
        return Err(ApiError::Conflict(detail.into()));
    }
    messages::check_tests(pool, team).await?;
    let mails = to.iter().filter(|to| to.channel == "email").count();
    let mut test = AlertTest {
        destination_count: to.len() - mails,
        email_recipient_count: mails,
        failed_delivery_channels: vec![],
    };
    if context.config.email.is_none() && mails > 0 {
        if test.destination_count == 0 {
            let detail = "Email delivery is unavailable for this instance.";
            return Err(ApiError::Unavailable(detail.into()));
        }
        to.retain(|to| to.channel != "email");
        test.email_recipient_count = 0;
        test.failed_delivery_channels.push("email");
    }
    let lines = vec!["This is a test. No action is needed.".to_owned()];
    let notice = check::notice(&context, &alert, &insight, "Firing", lines, None, true);
    let mut db = pool.begin().await?;
    for to in &to {
        messages::put(
            &mut db,
            &context,
            team,
            About::Test { alert: id },
            to,
            &notice,
        )
        .await?;
    }
    db.commit().await?;
    Ok((StatusCode::ACCEPTED, Json(test)))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct Simulation {
    /// Id of the insight.
    insight: i64,
    #[schema(value_type = Object)]
    detector_config: Value,
    #[serde(default)]
    series_index: u32,
    /// How far back to look, such as `-90d`. Values that are only needed to judge the first ones
    /// are loaded as well, and are not in the result. If absent, twice the time that the
    /// settings need.
    date_from: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SimulationResult {
    data: Vec<f64>,
    dates: Vec<String>,
    /// Null where there are not enough values before.
    scores: Vec<Option<f64>>,
    triggered_indices: Vec<usize>,
    triggered_dates: Vec<String>,
    interval: Option<String>,
    total_points: usize,
    anomaly_count: usize,
    /// Each value by itself, if the insight has a breakdown. The fields above are the first.
    breakdown_results: Option<Vec<SimulatedSeries>>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SimulatedSeries {
    label: String,
    data: Vec<f64>,
    dates: Vec<String>,
    scores: Vec<Option<f64>>,
    triggered_indices: Vec<usize>,
    triggered_dates: Vec<String>,
    total_points: usize,
    anomaly_count: usize,
}

/// So many values of a breakdown are shown.
const MAX_SIMULATED: usize = 25;

impl From<Scored> for SimulatedSeries {
    fn from(scored: Scored) -> Self {
        let date = |index: &usize| scored.dates.get(*index).cloned();
        Self {
            triggered_dates: scored.triggered.iter().filter_map(date).collect(),
            total_points: scored.values.len(),
            anomaly_count: scored.triggered.len(),
            label: scored.label,
            data: scored.values,
            dates: scored.dates,
            scores: scored.scores,
            triggered_indices: scored.triggered,
        }
    }
}

/// Which values of an insight these settings find unusual. Saves nothing.
#[utoipa::path(post, path = "/api/projects/{project_id}/alerts/simulate/", tag = TAG,
    operation_id = "simulateAlert", params(("project_id" = i64, Path)),
    request_body = Simulation,
    responses((status = 200, body = SimulationResult), (status = 400, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn simulate(
    State(context): State<Context>,
    headers: HeaderMap,
    Params(team): Params<i64>,
    Input(input): Input<Simulation>,
) -> Result<Json<SimulationResult>, ApiError> {
    let access = access(&context, &headers, team, Scope::read("alert")).await?;
    let insight = shared::insight(&context.postgres, &access.team, input.insight).await?;
    let missing = || ApiError::invalid("insight", "This insight does not exist.");
    let insight = insight.ok_or_else(missing)?;
    let is_trend = crate::evaluate::source(&insight.query)["kind"] == "TrendsQuery";
    let config = json!({"type": "TrendsAlertConfig", "series_index": input.series_index});
    let plan = Plan::new(&Settings {
        query: &insight.query,
        condition: &json!({"type": "absolute_value"}),
        threshold: None,
        config: is_trend.then_some(&config),
        detector: Some(&input.detector_config),
        delay: 0,
    });
    let plan = plan.map_err(problem)?;
    let interval = crate::evaluate::source(&insight.query)["interval"].as_str();
    let mut filters = plan.filters.clone();
    // The first values of the time are judged with those before it.
    let mut hidden = 0;
    if let Some(filters) = &mut filters {
        let needed = filters["date_from"].as_str().unwrap_or("-60d").to_owned();
        filters["date_from"] = match &input.date_from {
            None => json!(double(&needed)),
            Some(from) => {
                let longer = lead(from, interval.unwrap_or("day"), plan.lead());
                let detail = "Must be a length such as -30d.";
                let longer = longer.ok_or(ApiError::invalid("date_from", detail))?;
                hidden = longer.1;
                json!(longer.0)
            }
        };
    }
    let request = QueryRequest {
        query: insight.query.clone(),
        filters_override: filters,
        variables_override: None,
        freshness: Freshness::CacheAllowed,
    };
    let answer = context.query.run(access.team.id, request).await?;
    let scored = plan.scores(&answer);
    let scored = scored.map_err(|detail| ApiError::invalid("insight", detail))?;
    let all: Vec<SimulatedSeries> = scored
        .into_iter()
        .take(MAX_SIMULATED)
        .map(|series| series.after(hidden).into())
        .collect();
    let first = all.first();
    let first = first.ok_or(ApiError::invalid("insight", "The insight has no values."))?;
    Ok(Json(SimulationResult {
        data: first.data.clone(),
        dates: first.dates.clone(),
        scores: first.scores.clone(),
        triggered_indices: first.triggered_indices.clone(),
        triggered_dates: first.triggered_dates.clone(),
        total_points: first.total_points,
        anomaly_count: first.anomaly_count,
        interval: interval.map(str::to_owned),
        breakdown_results: plan.has_breakdown().then_some(all),
    }))
}

/// A time longer by `extra` values of the insight, and how many of the first values that adds.
fn lead(from: &str, interval: &str, extra: usize) -> Option<(String, usize)> {
    let text = from.strip_prefix('-')?;
    let (count, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
    let count: usize = count.parse().ok().filter(|count| *count <= 10_000)?;
    let hours = |unit: &str| match unit {
        "h" => Some(1),
        "d" => Some(24),
        "w" => Some(7 * 24),
        "m" => Some(31 * 24),
        "q" => Some(92 * 24),
        "y" => Some(366 * 24),
        _ => None,
    };
    let (own, for_one) = match interval {
        "minute" | "second" => ("h", 60),
        "hour" => ("h", 1),
        "week" => ("w", 1),
        "month" => ("m", 1),
        "quarter" => ("q", 1),
        "year" => ("y", 1),
        _ => ("d", 1),
    };
    // Whole periods of the insight, as many as are needed at least.
    let periods = (count * hours(unit)?).div_ceil(hours(own)?);
    let extra = extra.div_ceil(for_one);
    Some((format!("-{}{own}", periods + extra), extra * for_one))
}

/// `-30d` becomes `-60d`.
fn double(text: &str) -> String {
    let count: u32 = text
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap_or(30);
    let unit = text.chars().next_back().unwrap_or('d');
    format!("-{}{unit}", count * 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_times() {
        let hours = |text| relative(text, true).map(|time| (time - Utc::now()).num_minutes() + 1);
        assert_eq!(hours("2h"), Some(120));
        assert_eq!(hours("1d"), Some(1440));
        assert!(relative("-24h", false).unwrap() < Utc::now());
        assert!(relative("2027-01-01T00:00:00Z", true).is_some());
        for bad in ["", "h", "soon", "5x", "99999999h", "-", "2é"] {
            assert_eq!(relative(bad, true), None, "{bad}");
        }
        assert_eq!(double("-31d"), "-62d");
        let longer = |text: &str, extra| Some((text.to_owned(), extra));
        assert_eq!(lead("-30d", "day", 91), longer("-121d", 91));
        assert_eq!(lead("-7d", "hour", 10), longer("-178h", 10));
        assert_eq!(lead("-12w", "week", 2), longer("-14w", 2));
        assert_eq!(lead("-1h", "minute", 61), longer("-3h", 120));
        for bad in ["", "-", "30d", "-xd", "2026-01-01", "-3é"] {
            assert_eq!(lead(bad, "day", 1), None, "{bad}");
        }
    }
}
