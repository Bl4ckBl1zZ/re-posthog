//! Changes of flags that are applied later.

use std::sync::Arc;
use std::time::Duration;

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::{TeamId, UserId};
use app_core::jobs::{JobError, JobHandler};
use app_core::teams::Team;
use async_trait::async_trait;
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{Connection, PgConnection, Row};
use tokio_util::sync::CancellationToken;
use utoipa::{IntoParams, ToSchema};

use crate::PAYLOAD_PURPOSE;
use crate::api::{Input, Page, PageQuery, Params, QueryOf};
use crate::edit::{self, FlagChange};
use crate::filters;
use crate::record::{Record, SCOPE, user_json};
use crate::repeat::{self, Repeat};
use crate::sdk::REDACTED;
use crate::store::store;

const TAG: &str = "feature_flags";

/// A change that waits for its time, in the format of PostHog's API.
#[derive(Debug, Serialize, ToSchema)]
pub struct ScheduledChange {
    id: i64,
    team_id: i64,
    /// The id of the flag.
    record_id: String,
    /// Always `FeatureFlag`.
    model_name: &'static str,
    /// `operation` and `value`.
    #[schema(value_type = Object)]
    payload: Value,
    scheduled_at: DateTime<Utc>,
    executed_at: Option<DateTime<Utc>>,
    /// Why it could not be applied.
    failure_reason: Option<String>,
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    /// False with an interval or a cron expression: paused.
    is_recurring: bool,
    recurrence_interval: Option<String>,
    cron_expression: Option<String>,
    /// In which the cron expression is meant.
    timezone: Option<String>,
    end_date: Option<DateTime<Utc>>,
    /// Of a repeated change.
    last_executed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewScheduledChange {
    /// The id of the flag, as text or as a number.
    #[schema(value_type = String)]
    record_id: Value,
    /// `FeatureFlag`.
    model_name: String,
    /// `operation` is `update_status` (`value` is true or false),
    /// `add_release_condition` (`value.groups`) or `update_variants`
    /// (`value.variants` and `value.payloads`).
    #[schema(value_type = Object)]
    payload: Value,
    /// The first time, if it is repeated.
    scheduled_at: DateTime<Utc>,
    /// Not for `add_release_condition`, which would add the same again and again.
    #[serde(default)]
    is_recurring: bool,
    /// `daily`, `weekly`, `monthly` or `yearly`.
    recurrence_interval: Option<String>,
    /// Instead of an interval: five fields, in the time zone of the project.
    cron_expression: Option<String>,
    /// Not repeated after this.
    end_date: Option<DateTime<Utc>>,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct ScheduledChangeEdit {
    #[schema(value_type = Option<Object>)]
    payload: Option<Value>,
    scheduled_at: Option<DateTime<Utc>>,
    /// False pauses it.
    is_recurring: Option<bool>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    recurrence_interval: Option<Option<String>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    cron_expression: Option<Option<String>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>, format = DateTime)]
    end_date: Option<Option<DateTime<Utc>>>,
}

/// Tells null, which clears a field, from a field that is absent.
fn given<'de, D, T>(from: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(from).map(Some)
}

/// When a change comes, and comes again.
struct Times {
    run_at: DateTime<Utc>,
    is_recurring: bool,
    interval: Option<String>,
    cron: Option<String>,
    end: Option<DateTime<Utc>>,
}

impl Times {
    fn check(&self, payload: &Value, is_new: bool) -> Result<(), ApiError> {
        let fail = |attr: &str, detail: &str| Err(ApiError::invalid(attr, detail));
        let is_interval = |interval: &String| repeat::INTERVALS.contains(&interval.as_str());
        if self.cron.is_some() && self.interval.is_some() {
            return fail(
                "cron_expression",
                "Cannot set both cron_expression and recurrence_interval. Use one or the other.",
            );
        }
        if self
            .cron
            .as_ref()
            .is_some_and(|cron| cron.len() > 100 || repeat::parse(cron).is_none())
        {
            return fail(
                "cron_expression",
                "Invalid cron expression. Use standard 5-field cron syntax (e.g., '0 9 * * 1-5').",
            );
        }
        if self.interval.as_ref().is_some_and(|i| !is_interval(i)) {
            return fail(
                "recurrence_interval",
                "Must be one of: daily, weekly, monthly, yearly",
            );
        }
        if self.is_recurring && self.cron.is_none() && self.interval.is_none() {
            return fail(
                "recurrence_interval",
                "Either recurrence_interval or cron_expression is required when is_recurring is true.",
            );
        }
        if self.is_recurring && payload["operation"] == "add_release_condition" {
            return fail(
                "payload",
                "Recurring schedules are not supported for add_release_condition because it \
                 appends conditions on each run, creating duplicates.",
            );
        }
        if is_new && !self.is_recurring && (self.cron.is_some() || self.interval.is_some()) {
            return fail(
                "is_recurring",
                "A new schedule with recurrence_interval or cron_expression needs is_recurring.",
            );
        }
        if self.end.is_some_and(|end| end <= self.run_at) {
            return fail(
                "end_date",
                "End date must be after the scheduled start date.",
            );
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ScheduleQuery {
    /// Only changes of this flag.
    record_id: Option<String>,
    model_name: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

const COLUMNS: &str = concat!(
    "s.id, f.team_id, s.flag_id, s.change, s.run_at, s.executed_at, s.last_error, ",
    "s.is_recurring, s.recurrence_interval, s.cron_expression, s.timezone, s.end_date, ",
    "s.last_executed_at, ",
    "f.has_encrypted_payloads, ",
    user_json!("s.created_by"),
    " AS created_by"
);

fn show(context: &Context, row: &sqlx::postgres::PgRow) -> Result<ScheduledChange, ApiError> {
    let mut stored: Value = row.try_get("change")?;
    let (mut payload, secret) = open(context, stored.clone()).unwrap_or_else(|error| {
        tracing::error!(%error, "the payloads of a scheduled change cannot be opened");
        if let Value::Object(stored) = &mut stored {
            stored.retain(|name, _| name != SEALED && name != SECRET);
        }
        (stored, true)
    });
    if (secret || row.try_get("has_encrypted_payloads")?)
        && let Some(payloads) = payloads_of(&mut payload)
    {
        payloads
            .values_mut()
            .for_each(|payload| *payload = REDACTED.into());
    }
    Ok(ScheduledChange {
        id: row.try_get("id")?,
        team_id: row.try_get("team_id")?,
        record_id: row.try_get::<i64, _>("flag_id")?.to_string(),
        model_name: SCOPE,
        payload,
        scheduled_at: row.try_get("run_at")?,
        executed_at: row.try_get("executed_at")?,
        failure_reason: row.try_get("last_error")?,
        created_by: row.try_get("created_by")?,
        is_recurring: row.try_get("is_recurring")?,
        recurrence_interval: row.try_get("recurrence_interval")?,
        cron_expression: row.try_get("cron_expression")?,
        timezone: row.try_get("timezone")?,
        end_date: row.try_get("end_date")?,
        last_executed_at: row.try_get("last_executed_at")?,
    })
}

/// Where the payloads of a flag are stored in a scheduled change: always sealed, since
/// the flag can become one with encrypted payloads later.
const SEALED: &str = "sealed_payloads";
/// The payloads were secret when the change was made.
const SECRET: &str = "secret_payloads";

/// What is stored for a payload of the API.
fn seal(context: &Context, mut payload: Value, secret: bool) -> Value {
    let Value::Object(document) = &mut payload else {
        return payload;
    };
    // Nobody else may set our keys.
    document.retain(|name, _| matches!(name.as_str(), "operation" | "value"));
    let payloads = match document.get_mut("value") {
        Some(Value::Object(value)) => value.remove("payloads"),
        _ => None,
    };
    if let Some(payloads) = payloads {
        let sealed = context
            .secrets
            .seal_text(PAYLOAD_PURPOSE, &payloads.to_string());
        document.insert(SEALED.into(), sealed.into());
        document.insert(SECRET.into(), secret.into());
    }
    payload
}

/// The payload as somebody sent it, and whether its payloads are secret.
fn open(context: &Context, mut stored: Value) -> Result<(Value, bool), ApiError> {
    let Value::Object(document) = &mut stored else {
        return Ok((stored, false));
    };
    let secret = document.remove(SECRET) == Some(Value::Bool(true));
    if let Some(sealed) = document.remove(SEALED) {
        let sealed = sealed.as_str().unwrap_or_default();
        let plain = context.secrets.open_text(PAYLOAD_PURPOSE, sealed);
        let plain = plain.map_err(ApiError::internal)?;
        let payloads: Value = serde_json::from_str(&plain).map_err(ApiError::internal)?;
        if let Some(Value::Object(value)) = document.get_mut("value") {
            value.insert("payloads".into(), payloads);
        }
    }
    Ok((stored, secret))
}

fn payloads_of(payload: &mut Value) -> Option<&mut Map<String, Value>> {
    payload
        .get_mut("value")?
        .get_mut("payloads")?
        .as_object_mut()
}

/// Checks what does not depend on the flag. The rest shows when it is applied,
/// because other changes can come first.
async fn check_payload(payload: &Value) -> Result<(), ApiError> {
    let fail = |detail: &str| Err(ApiError::invalid("payload", detail));
    let Some(value) = payload.get("value") else {
        return fail("The payload needs an operation and a value.");
    };
    let part = |name: &str| value.get(name).cloned();
    let check = async |filters: Value| {
        let filters = filters.as_object().cloned().unwrap_or_default();
        filters::check_apart(filters, None).await.map(|_| ())
    };
    match payload["operation"].as_str() {
        Some("update_status") if value.is_boolean() => Ok(()),
        Some("update_status") => fail("The value of update_status must be true or false."),
        Some("add_release_condition") => match part("groups") {
            // The variants that conditions name are those of the flag.
            Some(Value::Array(mut groups)) if !groups.is_empty() => {
                for group in groups.iter_mut().filter_map(Value::as_object_mut) {
                    group.remove("variant");
                }
                check(json!({"groups": groups})).await
            }
            _ => fail("The value of add_release_condition needs a list of groups."),
        },
        Some("update_variants") => {
            let Some(Value::Array(variants)) = part("variants") else {
                return fail("The value of update_variants needs a list of variants.");
            };
            check(variants_change(variants, part("payloads")).into()).await
        }
        _ => fail("The operation must be update_status, add_release_condition or update_variants."),
    }
}

fn variants_change(variants: Vec<Value>, payloads: Option<Value>) -> Map<String, Value> {
    let multivariate = match variants.is_empty() {
        true => Value::Null,
        false => json!({"variants": variants}),
    };
    let payloads = payloads
        .filter(|payloads| !payloads.is_null())
        .unwrap_or_else(|| json!({}));
    Map::from_iter([
        ("multivariate".into(), multivariate),
        ("payloads".into(), payloads),
    ])
}

/// What the payload changes in the flag as it is now.
async fn change_of(payload: &Value, flag: &Record) -> Result<FlagChange, ApiError> {
    check_payload(payload).await?;
    let value = &payload["value"];
    let filters = match payload["operation"].as_str() {
        Some("update_status") => {
            return Ok(FlagChange {
                active: value.as_bool(),
                ..FlagChange::default()
            });
        }
        Some("add_release_condition") => {
            let conditions = [&flag.filters["groups"], &value["groups"]].into_iter();
            let conditions = conditions.filter_map(Value::as_array).flatten().cloned();
            let conditions: Vec<Value> = conditions.collect();
            Map::from_iter([("groups".into(), conditions.into())])
        }
        _ => {
            let variants = value["variants"].as_array().cloned().unwrap_or_default();
            variants_change(variants, value.get("payloads").cloned())
        }
    };
    Ok(FlagChange {
        filters: Some(filters),
        ..FlagChange::default()
    })
}

/// Lists scheduled changes of flags.
#[utoipa::path(get, path = "/api/projects/{team_id}/scheduled_changes",
    operation_id = "listScheduledChanges", tag = TAG,
    params(("team_id" = i64, Path), ScheduleQuery),
    responses((status = 200, body = Page<ScheduledChange>)))]
pub async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ScheduleQuery>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<ScheduledChange>>, ApiError> {
    let access = context
        .auth
        .team(&headers, TeamId(team), Scope::read(TAG_SCOPE))
        .await?;
    let page = PageQuery::new(query.limit, query.offset)?;
    let flag = match query.record_id.as_deref().map(str::parse::<i64>) {
        Some(Err(_)) => Some(0),
        Some(Ok(id)) => Some(id),
        None => None,
    };
    let known = query.model_name.is_none_or(|name| name == SCOPE);
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS}, count(*) OVER () AS total FROM scheduled_flag_changes s \
         JOIN feature_flags f ON f.id = s.flag_id \
         WHERE f.team_id = $1 AND ($2::bigint IS NULL OR s.flag_id = $2) AND $3 \
         ORDER BY s.run_at, s.id LIMIT $4 OFFSET $5"
    )));
    let rows = rows
        .bind(access.team.id)
        .bind(flag)
        .bind(known)
        .bind(page.limit)
        .bind(page.offset);
    let rows = rows.fetch_all(&context.postgres).await?;
    let total = rows.first().map_or(Ok(0), |row| row.try_get("total"))?;
    let results = rows.iter().map(|row| show(&context, row));
    let results = results.collect::<Result<_, _>>()?;
    Ok(Json(page.answer(&context, &uri, total, results)))
}

/// PostHog's name for what a key needs.
const TAG_SCOPE: &str = "feature_flag";

/// Schedules a change of a flag.
#[utoipa::path(post, path = "/api/projects/{team_id}/scheduled_changes",
    operation_id = "createScheduledChange", tag = TAG,
    params(("team_id" = i64, Path)), request_body = NewScheduledChange,
    responses((status = 201, body = ScheduledChange)))]
pub async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(new): Input<NewScheduledChange>,
) -> Result<(StatusCode, Json<ScheduledChange>), ApiError> {
    let access = context
        .auth
        .team(&headers, TeamId(team), Scope::write(TAG_SCOPE))
        .await?;
    if new.model_name != SCOPE {
        let detail = format!("\"{}\" is not a valid choice.", new.model_name);
        return Err(ApiError::invalid("model_name", detail));
    }
    check_payload(&new.payload).await?;
    let times = Times {
        run_at: new.scheduled_at,
        is_recurring: new.is_recurring,
        interval: new.recurrence_interval.filter(|text| !text.is_empty()),
        cron: new.cron_expression.filter(|text| !text.is_empty()),
        end: new.end_date,
    };
    times.check(&new.payload, true)?;
    let flag = match &new.record_id {
        Value::String(text) => text.trim().parse().ok(),
        other => other.as_i64(),
    };
    let missing = || ApiError::invalid("record_id", "Feature flag not found");
    let flag = Record::find(&context.postgres, access.team.id, flag.ok_or_else(missing)?).await;
    let flag = flag.map_err(|error| match error {
        ApiError::NotFound => missing(),
        other => other,
    })?;
    if flag.deleted {
        return Err(missing());
    }
    check_variants(&new.payload, &flag)?;
    let change = seal(&context, new.payload, flag.has_encrypted_payloads);
    let added = sqlx::query(sqlx::AssertSqlSafe(format!(
        "WITH s AS (INSERT INTO scheduled_flag_changes (flag_id, change, run_at, created_by, \
         is_recurring, recurrence_interval, cron_expression, end_date, timezone) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING *) \
         SELECT {COLUMNS} FROM s JOIN feature_flags f ON f.id = s.flag_id"
    )));
    let added = added
        .bind(flag.id)
        .bind(change)
        .bind(times.run_at)
        .bind(access.user_id)
        .bind(times.is_recurring)
        .bind(times.interval)
        .bind(times.cron)
        .bind(times.end)
        // Kept, so that a later change of the project does not move it.
        .bind(&access.team.timezone);
    let added = added.fetch_one(&context.postgres).await?;
    Ok((StatusCode::CREATED, Json(show(&context, &added)?)))
}

/// Refuses reserved names now. It is checked again when the change is applied.
fn check_variants(payload: &Value, flag: &Record) -> Result<(), ApiError> {
    let filters = json!({"multivariate": {"variants": payload["value"]["variants"]}});
    match filters.as_object() {
        Some(filters) => filters::check_reserved(filters, &flag.filters),
        None => Ok(()),
    }
}

/// The row, locked, if it can still be changed.
async fn waiting(
    connection: &mut PgConnection,
    team: TeamId,
    id: i64,
) -> Result<sqlx::postgres::PgRow, ApiError> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM scheduled_flag_changes s JOIN feature_flags f ON f.id = s.flag_id \
         WHERE f.team_id = $1 AND s.id = $2 FOR UPDATE OF s"
    )));
    let row = row.bind(team).bind(id).fetch_optional(connection).await?;
    row.ok_or(ApiError::NotFound)
}

/// Returns a scheduled change.
#[utoipa::path(get, path = "/api/projects/{team_id}/scheduled_changes/{id}",
    operation_id = "getScheduledChange", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = ScheduledChange)))]
pub async fn get(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<ScheduledChange>, ApiError> {
    let access = context
        .auth
        .team(&headers, TeamId(team), Scope::read(TAG_SCOPE))
        .await?;
    let mut connection = context.postgres.acquire().await?;
    let row = waiting(&mut connection, access.team.id, id).await?;
    Ok(Json(show(&context, &row)?))
}

/// Changes a scheduled change that is not applied yet.
#[utoipa::path(patch, path = "/api/projects/{team_id}/scheduled_changes/{id}",
    operation_id = "updateScheduledChange", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = ScheduledChangeEdit,
    responses((status = 200, body = ScheduledChange)))]
pub async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(edit): Input<ScheduledChangeEdit>,
) -> Result<Json<ScheduledChange>, ApiError> {
    let access = context
        .auth
        .team(&headers, TeamId(team), Scope::write(TAG_SCOPE))
        .await?;
    if let Some(payload) = &edit.payload {
        check_payload(payload).await?;
    }
    let mut transaction = context.postgres.begin().await?;
    let row = waiting(&mut transaction, access.team.id, id).await?;
    if row
        .try_get::<Option<DateTime<Utc>>, _>("executed_at")?
        .is_some()
        && !row.try_get::<bool, _>("is_recurring")?
    {
        let detail = "Cannot modify a scheduled change that has already executed.";
        return Err(ApiError::invalid("executed_at", detail));
    }
    let times = Times {
        run_at: edit
            .scheduled_at
            .map_or_else(|| row.try_get("run_at"), Ok)?,
        is_recurring: edit
            .is_recurring
            .map_or_else(|| row.try_get("is_recurring"), Ok)?,
        interval: edit
            .recurrence_interval
            .map_or_else(|| row.try_get("recurrence_interval"), Ok)?
            .filter(|text| !text.is_empty()),
        cron: edit
            .cron_expression
            .map_or_else(|| row.try_get("cron_expression"), Ok)?
            .filter(|text| !text.is_empty()),
        end: edit.end_date.map_or_else(|| row.try_get("end_date"), Ok)?,
    };
    times.check(
        edit.payload.as_ref().unwrap_or(&row.try_get("change")?),
        false,
    )?;
    let change = match edit.payload {
        None => None,
        Some(mut payload) => {
            let team = access.team.id;
            let flag = Record::find(&mut *transaction, team, row.try_get("flag_id")?).await?;
            check_variants(&payload, &flag)?;
            let (mut earlier, secret) = open(&context, row.try_get("change")?)?;
            let secret = secret || flag.has_encrypted_payloads;
            // What stands for a payload keeps the one of this change.
            if let (true, Some(new)) = (secret, payloads_of(&mut payload)) {
                let earlier = payloads_of(&mut earlier);
                for (key, new) in new.iter_mut().filter(|(_, new)| **new == REDACTED) {
                    if let Some(earlier) = earlier.as_ref().and_then(|earlier| earlier.get(key)) {
                        *new = earlier.clone();
                    }
                }
            }
            Some(seal(&context, payload, secret))
        }
    };
    let changed = "UPDATE scheduled_flag_changes \
                   SET change = coalesce($2, change), run_at = $3, is_recurring = $4, \
                   recurrence_interval = $5, cron_expression = $6, end_date = $7 WHERE id = $1";
    let changed = sqlx::query(changed)
        .bind(id)
        .bind(change)
        .bind(times.run_at)
        .bind(times.is_recurring)
        .bind(times.interval)
        .bind(times.cron)
        .bind(times.end);
    changed.execute(&mut *transaction).await?;
    let row = waiting(&mut transaction, access.team.id, id).await?;
    transaction.commit().await?;
    Ok(Json(show(&context, &row)?))
}

/// Cancels a scheduled change.
#[utoipa::path(delete, path = "/api/projects/{team_id}/scheduled_changes/{id}",
    operation_id = "deleteScheduledChange", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 204)))]
pub async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = context
        .auth
        .team(&headers, TeamId(team), Scope::write(TAG_SCOPE))
        .await?;
    let deleted = "DELETE FROM scheduled_flag_changes s USING feature_flags f \
                   WHERE f.id = s.flag_id AND f.team_id = $1 AND s.id = $2";
    let deleted = sqlx::query(deleted).bind(access.team.id).bind(id);
    match deleted.execute(&context.postgres).await?.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

/// Applies the changes whose time has come.
pub struct ApplyScheduledChanges;

pub fn job() -> Arc<dyn JobHandler> {
    Arc::new(ApplyScheduledChanges)
}

#[async_trait]
impl JobHandler for ApplyScheduledChanges {
    fn kind(&self) -> &'static str {
        "flags.scheduled_changes"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(30))
    }

    /// One run applies all that are due.
    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        // Changes that fail for a reason that may pass. Later ones of the same flag wait
        // for them, all others do not. The next run tries them again.
        let mut failed = Vec::new();
        while !stop.is_cancelled() {
            match apply_next(context, &mut failed).await {
                Ok(true) => {}
                Ok(false) => return Ok(()),
                Err(error) => return Err(JobError::Retry(error.to_string())),
            }
        }
        Err(JobError::Retry("stopped".into()))
    }
}

/// Applies one change, if one is due. Those of one flag keep their order. The change and
/// the note that it is done are one transaction, so it is applied once. `failed` has the
/// flags whose changes wait.
async fn apply_next(context: &Context, failed: &mut Vec<i64>) -> Result<bool, ApiError> {
    // Those that are paused neither run nor hold up others.
    const DUE: &str = "SELECT s.id, s.flag_id, s.change, s.created_by, s.run_at, s.is_recurring, \
         s.recurrence_interval, s.cron_expression, s.timezone, s.end_date, f.team_id \
         FROM scheduled_flag_changes s JOIN feature_flags f ON f.id = s.flag_id \
         WHERE s.executed_at IS NULL AND s.run_at <= now() AND s.flag_id <> ALL($1) \
         AND f.team_id IN (SELECT id FROM live_teams) \
         AND (s.is_recurring OR coalesce(s.recurrence_interval, s.cron_expression) IS NULL) \
         AND NOT EXISTS (SELECT FROM scheduled_flag_changes earlier \
           WHERE earlier.flag_id = s.flag_id AND earlier.executed_at IS NULL AND (earlier.is_recurring \
             OR coalesce(earlier.recurrence_interval, earlier.cron_expression) IS NULL) \
           AND (earlier.run_at, earlier.id) < (s.run_at, s.id)) \
         ORDER BY s.run_at, s.id LIMIT 1 FOR UPDATE OF s SKIP LOCKED";
    // To find a team can need a connection, so it comes before the transaction.
    let due = sqlx::query(DUE).bind(&*failed);
    let Some(row) = due.fetch_optional(&context.postgres).await? else {
        return Ok(false);
    };
    let team = TeamId(row.try_get("team_id")?);
    let found = context.teams.by_id(team).await;
    let mut transaction = context.postgres.begin().await?;
    let due = sqlx::query(DUE).bind(&*failed);
    let Some(row) = due.fetch_optional(&mut *transaction).await? else {
        return Ok(false);
    };
    if team != TeamId(row.try_get("team_id")?) {
        // Another process was faster. The next one is looked for again.
        return Ok(true);
    }
    let id: i64 = row.try_get("id")?;
    let now = Utc::now();
    let end: Option<DateTime<Utc>> = row.try_get("end_date")?;
    let repeat = match row.try_get("is_recurring")? {
        true => Repeat::new(
            row.try_get("recurrence_interval")?,
            row.try_get("cron_expression")?,
            row.try_get("timezone")?,
        ),
        false => None,
    };
    // Its time was over before it could run once more.
    if repeat.is_some() && end.is_some_and(|end| end <= now) {
        let over = "UPDATE scheduled_flag_changes SET executed_at = now() WHERE id = $1";
        sqlx::query(over)
            .bind(id)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        return Ok(true);
    }
    let result = match found {
        Ok(found) => apply(context, &mut transaction, found, &row).await,
        Err(error) => Err(error),
    };
    let failure = match &result {
        Ok(()) => None,
        Err(ApiError::NotFound) => Some("Feature flag not found.".to_owned()),
        Err(error @ (ApiError::Invalid { .. } | ApiError::Conflict(_))) => Some(error.to_string()),
        // Our fault or a temporary one: it stays due.
        Err(error) => {
            tracing::warn!(change = id, %error, "a scheduled change of a flag is tried again");
            failed.push(row.try_get("flag_id")?);
            return Ok(true);
        }
    };
    // A change that cannot be made ends the schedule, as in PostHog.
    let next = repeat.as_ref().filter(|_| failure.is_none());
    let next = match next {
        Some(repeat) => repeat.next(row.try_get("run_at")?, now),
        None => None,
    };
    let next = next.filter(|next| end.is_none_or(|end| *next <= end));
    sqlx::query(
        "UPDATE scheduled_flag_changes SET last_error = $2, run_at = coalesce($3, run_at), \
         executed_at = CASE WHEN $3 IS NULL THEN now() END, \
         last_executed_at = CASE WHEN $4 THEN now() ELSE last_executed_at END WHERE id = $1",
    )
    .bind(id)
    .bind(&failure)
    .bind(next)
    .bind(repeat.is_some() && failure.is_none())
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    store().changed(team);
    Ok(true)
}

async fn apply(
    context: &Context,
    connection: &mut PgConnection,
    team: Option<Arc<Team>>,
    row: &sqlx::postgres::PgRow,
) -> Result<(), ApiError> {
    // The flag exists, so its team does too, and is found later.
    let team = team.ok_or_else(|| ApiError::Unavailable("The team is not known yet.".into()))?;
    let (payload, secret) = open(context, row.try_get("change")?)?;
    let user = row.try_get::<Option<i64>, _>("created_by")?.map(UserId);
    let mut savepoint = connection.begin().await?;
    let flag = edit::lock_flag(&mut savepoint, &team, row.try_get("flag_id")?).await?;
    if flag.deleted {
        return Err(ApiError::NotFound);
    }
    if secret && !flag.has_encrypted_payloads {
        let detail = "The payloads of this change are secret, but those of the flag no longer are.";
        return Err(ApiError::invalid("payload", detail));
    }
    let change = change_of(&payload, &flag).await?;
    edit::update(&mut savepoint, context, &team, user, flag.id, change).await?;
    savepoint.commit().await?;
    Ok(())
}
