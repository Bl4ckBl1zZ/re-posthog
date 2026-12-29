//! The API for destinations.

use std::collections::BTreeMap;

use app_core::activity;
use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::{contains_pattern, with_slash};
use app_core::ids::TeamId;
use app_core::outgoing::{Failure, Message, Outcome};
use app_core::teams::Team;
use app_query::dates::Clock;
use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use crate::deliver::{Plan, contents};
use crate::events::{self, Stored};
use crate::filters::{self, Filter, FilterError, Members, unavailable};
use crate::internal;
use crate::mask::Masking;
use crate::store::{COLUMNS, Destination, Mapping, deliver_job, mappings, seal};
use crate::templates::{self, Template};

const SCOPE: &str = "hog_function";
const TAG: &str = "destinations";
const MOST: i64 = 200;
const MAX_INPUTS: usize = 256 << 10;
const MAX_MAPPINGS: usize = 20;

pub fn routes() -> OpenApiRouter<Context> {
    let endpoints = [
        routes!(list_templates),
        routes!(list, create),
        routes!(test),
        routes!(sample),
        routes!(get, update, delete),
        routes!(restore),
        routes!(duplicate),
        routes!(metrics),
        routes!(deliveries),
        routes!(retry),
    ];
    endpoints.into_iter().fold(OpenApiRouter::new(), with_slash)
}

type Inputs = Map<String, Value>;
type Body = Result<Json<Value>, JsonRejection>;

/// Reads a request body. The error says what is wrong with it.
pub fn read<T: DeserializeOwned>(body: Body) -> Result<T, ApiError> {
    let invalid = |detail| ApiError::Invalid {
        code: "parse_error",
        detail,
        attr: None,
    };
    let Json(value) = body.map_err(|error| invalid(error.body_text()))?;
    // Postgres cannot store them.
    if value.to_string().contains("\\u0000") {
        return Err(invalid("The JSON has null characters.".into()));
    }
    serde_json::from_value(value).map_err(|error| invalid(error.to_string()))
}

pub fn path<T>(path: Result<Path<T>, PathRejection>) -> Result<T, ApiError> {
    path.map(|Path(path)| path).map_err(|_| ApiError::NotFound)
}

pub fn query<T>(query: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    let query = query.map(|Query(query)| query);
    query.map_err(|error| ApiError::invalid("query", error.body_text()))
}

pub fn check_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    match name.chars().count() {
        0 => Err(ApiError::invalid("name", "This field may not be blank.")),
        1..=400 => Ok(name.to_owned()),
        _ => Err(ApiError::invalid("name", "At most 400 characters.")),
    }
}

/// Adds to the activity log, with the name that it has now. `detail` is an object.
pub async fn log(
    db: &mut sqlx::PgConnection,
    access: &TeamAccess,
    scope: &str,
    id: Uuid,
    action: &str,
    mut detail: Value,
) -> Result<(), ApiError> {
    // What is deleted here still has its row.
    let name: Option<String> = sqlx::query_scalar(
        "SELECT name FROM destinations WHERE id = $1
         UNION ALL SELECT name FROM batch_exports WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *db)
    .await?;
    detail["name"] = json!(name);
    let entry = activity::Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope,
        item: &id.to_string(),
        action,
        detail,
    };
    Ok(activity::record(db, entry).await?)
}

/// What a destination can be, with the fields of each form.
#[utoipa::path(get, path = "/api/projects/{team_id}/destination_templates",
    operation_id = "listDestinationTemplates", tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Vec<Template>), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn list_templates(
    State(context): State<Context>,
    headers: HeaderMap,
    team: Result<Path<TeamId>, PathRejection>,
) -> Result<Json<Vec<Template>>, ApiError> {
    let team = path(team)?;
    context
        .auth
        .team(&headers, team, Scope::read(SCOPE))
        .await?;
    Ok(Json(templates::all()))
}

/// From when and to when, where given.
pub type Times = (Option<DateTime<Utc>>, Option<DateTime<Utc>>);

/// What the page sends for a time: `-24h`, `-7d`, a date, or a time with its zone.
pub fn times(team: &Team, from: Option<&str>, to: Option<&str>) -> Result<Times, ApiError> {
    let clock = Clock {
        now: Utc::now(),
        timezone: team.timezone.parse().unwrap_or(chrono_tz::UTC),
        week_starts_monday: team.week_starts_monday,
    };
    let given = |text: &&str| !text.is_empty();
    let range = clock.range(from.filter(given), to.filter(given), false);
    let range =
        range.map_err(|text| ApiError::invalid("date_from", format!("`{text}` is not a date.")))?;
    Ok((range.from, range.to))
}

/// The zone of the project, as Postgres takes it.
pub fn zone(team: &Team) -> String {
    let zone: chrono_tz::Tz = team.timezone.parse().unwrap_or(chrono_tz::UTC);
    zone.name().to_owned()
}

/// Deliveries of the last 24 hours.
#[derive(Debug, Default, Clone, Serialize, ToSchema)]
pub struct DeliveryCounts {
    sent: i64,
    failed: i64,
    pending: i64,
}

/// Finished deliveries of a day in UTC, for the small chart of a list.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DayCount {
    pub day: chrono::NaiveDate,
    pub sent: i64,
    pub failed: i64,
}

/// The last 7 days without gaps, today last.
pub fn week(rows: &[(chrono::NaiveDate, i64, i64)]) -> Vec<DayCount> {
    let today = Utc::now().date_naive();
    let day = |ago: u64| {
        let day = today - chrono::Days::new(ago);
        let row = rows.iter().find(|(one, ..)| *one == day);
        let (_, sent, failed) = row.copied().unwrap_or((day, 0, 0));
        DayCount { day, sent, failed }
    };
    (0..7).rev().map(day).collect()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DestinationView {
    id: Uuid,
    name: String,
    description: String,
    template_id: String,
    /// Secret ones that are set are `{"secret": true}`.
    #[schema(value_type = Object)]
    inputs: Map<String, Value>,
    #[schema(value_type = Object)]
    filters: Value,
    /// Absent or null: it runs for each event.
    masking: Option<Masking>,
    /// Another content for some of the events. The first that fits counts.
    mappings: Vec<Mapping>,
    enabled: bool,
    /// Why it was switched off by itself.
    disabled_reason: Option<String>,
    /// Why one that was moved from PostHog is off, and what to do.
    moved_note: Option<String>,
    /// Failed attempts since the last one that worked.
    failures: i32,
    failing_since: Option<DateTime<Utc>>,
    /// `id`, `first_name` and `email`.
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    last_day: DeliveryCounts,
    /// Only in the list, where each row has a small chart.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    last_week: Vec<DayCount>,
}

fn view(context: &Context, row: Destination, last_day: DeliveryCounts) -> DestinationView {
    let mut inputs = row.inputs.as_object().cloned().unwrap_or_default();
    // Unreadable ones have to be entered again.
    for key in row.secrets(&context.secrets).unwrap_or_default().keys() {
        inputs.insert(key.clone(), json!({"secret": true}));
    }
    DestinationView {
        id: row.id,
        name: row.name,
        description: row.description,
        template_id: row.template_id,
        inputs,
        filters: row.filters,
        masking: row
            .masking
            .and_then(|masking| serde_json::from_value(masking).ok()),
        // Unreadable ones have to be entered again, and stop the deliveries.
        mappings: mappings(&row.mappings).unwrap_or_default(),
        enabled: row.enabled,
        disabled_reason: row.disabled_reason,
        moved_note: row.moved_note,
        failures: row.failures,
        failing_since: row.failing_since,
        created_by: row.created_by,
        created_at: row.created_at,
        updated_at: row.updated_at,
        last_day,
        last_week: vec![],
    }
}

async fn find(
    db: impl sqlx::PgExecutor<'_>,
    team: TeamId,
    id: Uuid,
) -> Result<Destination, ApiError> {
    let sql = format!(
        "SELECT {COLUMNS} FROM destinations WHERE id = $1 AND team_id = $2 AND deleted_at IS NULL"
    );
    let row = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(id).bind(team);
    Ok(row.fetch_one(db).await?)
}

async fn counts(
    context: &Context,
    ids: &[Uuid],
) -> Result<BTreeMap<Uuid, DeliveryCounts>, ApiError> {
    let rows: Vec<(Uuid, String, i64)> = sqlx::query_as(
        "SELECT destination_id, status, count(*) FROM destination_deliveries
         WHERE destination_id = ANY($1)
             AND (status = 'pending' OR created_at > now() - interval '1 day')
         GROUP BY 1, 2",
    )
    .bind(ids)
    .fetch_all(&context.postgres)
    .await?;
    let mut found: BTreeMap<Uuid, DeliveryCounts> = BTreeMap::new();
    for (id, status, count) in rows {
        let counts = found.entry(id).or_default();
        match status.as_str() {
            "sent" => counts.sent = count,
            "failed" => counts.failed = count,
            "pending" => counts.pending = count,
            _ => {}
        }
    }
    Ok(found)
}

type Days = BTreeMap<Uuid, Vec<(chrono::NaiveDate, i64, i64)>>;

/// By destination, for [`week`].
async fn last_weeks(context: &Context, ids: &[Uuid]) -> Result<Days, ApiError> {
    let rows: Vec<(Uuid, chrono::NaiveDate, i64, i64)> = sqlx::query_as(
        "SELECT destination_id, (created_at AT TIME ZONE 'UTC')::date,
             count(*) FILTER (WHERE status = 'sent'), count(*) FILTER (WHERE status = 'failed')
         FROM destination_deliveries
         WHERE destination_id = ANY($1) AND created_at > now() - interval '7 days'
         GROUP BY 1, 2",
    )
    .bind(ids)
    .fetch_all(&context.postgres)
    .await?;
    let mut found = Days::new();
    for (id, day, sent, failed) in rows {
        found.entry(id).or_default().push((day, sent, failed));
    }
    Ok(found)
}

#[utoipa::path(get, path = "/api/projects/{team_id}/destinations",
    operation_id = "listDestinations", tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Vec<DestinationView>), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn list(
    State(context): State<Context>,
    headers: HeaderMap,
    team: Result<Path<TeamId>, PathRejection>,
) -> Result<Json<Vec<DestinationView>>, ApiError> {
    let team = path(team)?;
    context
        .auth
        .team(&headers, team, Scope::read(SCOPE))
        .await?;
    let sql = format!(
        "SELECT {COLUMNS} FROM destinations WHERE team_id = $1 AND deleted_at IS NULL
         ORDER BY lower(name), id"
    );
    let rows: Vec<Destination> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(team)
        .fetch_all(&context.postgres)
        .await?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let mut counts = counts(&context, &ids).await?;
    let weeks = last_weeks(&context, &ids).await?;
    let views = rows.into_iter().map(|row| {
        let last_day = counts.remove(&row.id).unwrap_or_default();
        let last_week = week(weeks.get(&row.id).map_or(&[], Vec::as_slice));
        DestinationView {
            last_week,
            ..view(&context, row, last_day)
        }
    });
    Ok(Json(views.collect()))
}

#[utoipa::path(get, path = "/api/projects/{team_id}/destinations/{id}",
    operation_id = "getDestination", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = DestinationView), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn get(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
) -> Result<Json<DestinationView>, ApiError> {
    let (team, id) = path(ids)?;
    context
        .auth
        .team(&headers, team, Scope::read(SCOPE))
        .await?;
    let row = find(&context.postgres, team, id).await?;
    let last_day = counts(&context, &[id]).await?.remove(&id);
    Ok(Json(view(&context, row, last_day.unwrap_or_default())))
}

#[derive(Debug, Deserialize, ToSchema)]
struct NewDestination {
    name: String,
    #[serde(default)]
    description: String,
    template_id: String,
    #[serde(default)]
    #[schema(value_type = Object)]
    inputs: Map<String, Value>,
    /// PostHog's format: `events`, `actions`, `properties`, `filter_test_accounts`.
    #[serde(default)]
    #[schema(value_type = Object)]
    filters: Map<String, Value>,
    /// To run only once in some time.
    #[serde(default)]
    #[schema(value_type = Option<Masking>)]
    masking: Value,
    /// Another content for some of the events, at most 20. The first that fits counts.
    #[serde(default)]
    mappings: Vec<Mapping>,
    #[serde(default = "yes")]
    enabled: bool,
}

fn yes() -> bool {
    true
}

/// What is absent stays as it is.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
struct DestinationChange {
    name: Option<String>,
    description: Option<String>,
    /// All of them. A secret that is absent or `{"secret": true}` stays, and null
    /// removes it.
    #[schema(value_type = Option<Object>)]
    inputs: Option<Map<String, Value>>,
    #[schema(value_type = Option<Object>)]
    filters: Option<Map<String, Value>>,
    /// Null: it runs for each event.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Masking>)]
    masking: Option<Value>,
    /// All of them.
    mappings: Option<Vec<Mapping>>,
    enabled: Option<bool>,
}

/// So that null is not the same as nothing.
fn given<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(value).map(Some)
}

fn template(id: &str) -> Result<Template, ApiError> {
    let missing = || ApiError::invalid("template_id", "There is no such template.");
    templates::find(id).ok_or_else(missing)
}

/// Whether requests go to the same server as before. The address is read as it is when a request
/// is sent. Where a template chooses the server, only the same text counts as the same.
fn stays_on_server(new: &Map<String, Value>, old: &Value) -> bool {
    let place = |url: &str| {
        // A template takes some away, and so the address that is sent would be another one.
        if url.contains('\\') {
            return None;
        }
        let url = reqwest::Url::parse(url).ok()?;
        let port = url.port_or_known_default();
        let parts = [
            url.scheme(),
            url.username(),
            url.password().unwrap_or_default(),
            url.host_str()?,
        ];
        // Braces in the name of a user are encoded.
        let is_fixed = |part: &&str| !part.contains('{') && !part.contains("%7B");
        let is_fixed = parts.iter().all(is_fixed);
        is_fixed.then(|| (parts.map(str::to_owned), port))
    };
    let new = new.get("url").and_then(Value::as_str).unwrap_or_default();
    let old = old["url"].as_str().unwrap_or_default();
    new == old || place(new).is_some_and(|new| Some(new) == place(old))
}

/// Checks the inputs and splits them into those of the form and the secret ones.
fn prepare(
    context: &Context,
    template: &Template,
    mut new: Map<String, Value>,
    old: Option<&Destination>,
) -> Result<(Inputs, Inputs), ApiError> {
    if Value::from(new.clone()).to_string().len() > MAX_INPUTS {
        return Err(ApiError::invalid(
            "inputs",
            "The inputs are longer than 256 KB.",
        ));
    }
    let secret_keys = template.inputs.iter().filter(|input| input.secret);
    let secret_keys: Vec<&str> = secret_keys.map(|input| input.key).collect();
    // The form sends all fields. Who makes one with the API and leaves some out gets what the
    // form starts with, and not an empty message. Null is empty on purpose.
    if old.is_none() {
        for field in &template.inputs {
            if !field.secret && !field.default.is_null() && !new.contains_key(field.key) {
                new.insert(field.key.to_owned(), field.default.clone());
            }
        }
    }
    // Unreadable secrets are the same as none.
    let kept = old.and_then(|old| old.secrets(&context.secrets).ok());
    let mut kept = kept.unwrap_or_default();
    let mut uses_kept = false;
    for key in &secret_keys {
        let stays = match new.get(*key) {
            None => true,
            Some(value) => *value == json!({"secret": true}),
        };
        if stays {
            new.remove(*key);
            if let Some(value) = kept.remove(*key) {
                uses_kept |= *key != "url";
                new.insert((*key).to_owned(), value);
            }
        }
    }
    // Otherwise somebody could read a secret by sending it to a server of their own.
    if let Some(old) = old
        && uses_kept
        && !secret_keys.contains(&"url")
        && !stays_on_server(&new, &old.inputs)
    {
        let detail = "The address belongs to another server now. Enter the secrets again.";
        return Err(ApiError::invalid("inputs.url", detail));
    }
    let checked = template.check(&new, &context.config.network());
    let checked =
        checked.map_err(|(key, detail)| ApiError::invalid(&format!("inputs.{key}"), detail))?;
    Ok(checked
        .into_iter()
        .partition(|(key, _)| !secret_keys.contains(&key.as_str())))
}

async fn check_filters(
    context: &Context,
    access: &TeamAccess,
    filters: &Map<String, Value>,
) -> Result<Filter, ApiError> {
    let filters = Value::from(filters.clone());
    let filter = filters::for_team(context, &access.team, &filters).await;
    filter.map_err(|error| match error {
        FilterError::Wrong(detail) => ApiError::invalid("filters", detail),
        FilterError::Database(error) => error,
    })
}

/// Checks the contents for some of the events, and leaves out inputs that do not exist.
async fn check_mappings(
    context: &Context,
    access: &TeamAccess,
    template: &Template,
    mut mappings: Vec<Mapping>,
) -> Result<Vec<Mapping>, ApiError> {
    if mappings.len() > MAX_MAPPINGS {
        let detail = format!("At most {MAX_MAPPINGS} contents.");
        return Err(ApiError::invalid("mappings", detail));
    }
    if json!(mappings).to_string().len() > MAX_INPUTS {
        let detail = "The contents are longer than 256 KB.";
        return Err(ApiError::invalid("mappings", detail));
    }
    for (place, mapping) in mappings.iter_mut().enumerate() {
        let attr = |field: &str| format!("mappings.{place}.{field}");
        let filter = check_filters(context, access, &mapping.filters).await;
        filter.map_err(|error| match error {
            ApiError::Invalid { detail, .. } => ApiError::invalid(&attr("filters"), detail),
            error => error,
        })?;
        // Only what is given is checked: the rest is the same for all events.
        let mut given = template.clone();
        given
            .inputs
            .retain(|field| mapping.inputs.contains_key(field.key));
        for field in &given.inputs {
            // Or whoever may change this could send a secret to a server of their own.
            if field.secret || field.key == "url" {
                let detail = "This is the same for all events.";
                return Err(ApiError::invalid(
                    &attr(&format!("inputs.{}", field.key)),
                    detail,
                ));
            }
        }
        let checked = given.check(&mapping.inputs, &context.config.network());
        checked
            .map_err(|(key, detail)| ApiError::invalid(&attr(&format!("inputs.{key}")), detail))?;
        mapping
            .inputs
            .retain(|key, _| given.inputs.iter().any(|field| field.key == key));
    }
    Ok(mappings)
}

async fn has_room(context: &Context, team: TeamId) -> Result<(), ApiError> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM destinations WHERE team_id = $1 AND deleted_at IS NULL",
    )
    .bind(team)
    .fetch_one(&context.postgres)
    .await?;
    if count >= MOST {
        let detail = format!("A project can have {MOST} destinations.");
        return Err(ApiError::invalid("name", detail));
    }
    Ok(())
}

#[utoipa::path(post, path = "/api/projects/{team_id}/destinations",
    operation_id = "createDestination", tag = TAG, params(("team_id" = i64, Path)),
    request_body = NewDestination,
    responses((status = 201, body = DestinationView), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn create(
    State(context): State<Context>,
    headers: HeaderMap,
    team: Result<Path<TeamId>, PathRejection>,
    body: Body,
) -> Result<(StatusCode, Json<DestinationView>), ApiError> {
    let team = path(team)?;
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let new: NewDestination = read(body)?;
    let name = check_name(&new.name)?;
    let template = template(&new.template_id)?;
    let (inputs, secrets) = prepare(&context, &template, new.inputs, None)?;
    check_filters(&context, &access, &new.filters).await?;
    let masking = Masking::read(new.masking)?;
    let mappings = check_mappings(&context, &access, &template, new.mappings).await?;
    has_room(&context, team).await?;
    let id = Uuid::new_v4();
    let mut transaction = context.postgres.begin().await?;
    sqlx::query(
        "INSERT INTO destinations (id, team_id, name, description, template_id, inputs,
             secret_inputs, filters, enabled, created_by, masking, mappings)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(id)
    .bind(team)
    .bind(name)
    .bind(new.description)
    .bind(template.id)
    .bind(Value::from(inputs))
    .bind(seal(&context.secrets, id, &secrets))
    .bind(Value::from(new.filters))
    .bind(new.enabled)
    .bind(access.user_id)
    .bind(masking.map(|masking| json!(masking)))
    .bind(json!(mappings))
    .execute(&mut *transaction)
    .await?;
    log(
        &mut transaction,
        &access,
        "HogFunction",
        id,
        "created",
        json!({}),
    )
    .await?;
    transaction.commit().await?;
    let row = find(&context.postgres, team, id).await?;
    let view = view(&context, row, DeliveryCounts::default());
    Ok((StatusCode::CREATED, Json(view)))
}

/// Switching it on again also sends what has waited since.
#[utoipa::path(patch, path = "/api/projects/{team_id}/destinations/{id}",
    operation_id = "updateDestination", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = DestinationChange,
    responses((status = 200, body = DestinationView), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn update(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
    body: Body,
) -> Result<Json<DestinationView>, ApiError> {
    let (team, id) = path(ids)?;
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let change: DestinationChange = read(body)?;
    if let Some(filters) = &change.filters {
        check_filters(&context, &access, filters).await?;
    }
    let masking = change.masking.map(Masking::read).transpose()?;
    let mut transaction = context.postgres.begin().await?;
    sqlx::query("SELECT FROM destinations WHERE id = $1 AND team_id = $2 FOR UPDATE")
        .bind(id)
        .bind(team)
        .execute(&mut *transaction)
        .await?;
    let old = find(&mut *transaction, team, id).await?;
    let name = change.name.as_deref().map(check_name).transpose()?;
    let mappings = match change.mappings {
        Some(new) => {
            let template = template(&old.template_id)?;
            Some(check_mappings(&context, &access, &template, new).await?)
        }
        None => None,
    };
    let mut fields = vec![];
    let (mut inputs, mut secret_inputs) = (old.inputs.clone(), old.secret_inputs.clone());
    if let Some(new) = change.inputs {
        let template = template(&old.template_id)?;
        let (plain, secrets) = prepare(&context, &template, new, Some(&old))?;
        inputs = plain.into();
        secret_inputs = seal(&context.secrets, id, &secrets);
        fields.push("inputs");
    }
    for (field, is_changed) in [
        ("name", name.is_some()),
        ("description", change.description.is_some()),
        ("filters", change.filters.is_some()),
        ("masking", masking.is_some()),
        ("mappings", mappings.is_some()),
        ("enabled", change.enabled.is_some()),
    ] {
        if is_changed {
            fields.push(field);
        }
    }
    let is_switched_on = change.enabled == Some(true) && !old.enabled;
    if is_switched_on && old.moved_note.is_some() {
        // One from PostHog can lack something, such as the address of a channel.
        let now = Destination {
            inputs: inputs.clone(),
            secret_inputs: secret_inputs.clone(),
            ..old.clone()
        };
        let all = now.all_inputs(&context.secrets).unwrap_or_default();
        let checked = template(&old.template_id)?.check(&all, &context.config.network());
        checked.map_err(|(key, error)| ApiError::invalid(&format!("inputs.{key}"), error))?;
    }
    sqlx::query(
        "UPDATE destinations SET name = coalesce($2, name),
             description = coalesce($3, description), inputs = $4, secret_inputs = $5,
             filters = coalesce($6, filters), enabled = coalesce($7, enabled),
             disabled_reason = CASE WHEN $7 IS NULL THEN disabled_reason END,
             moved_note = CASE WHEN $7 THEN NULL ELSE moved_note END,
             failures = CASE WHEN $8 THEN 0 ELSE failures END,
             failing_since = CASE WHEN $8 THEN NULL ELSE failing_since END,
             paused_until = CASE WHEN $8 OR $9 THEN NULL ELSE paused_until END,
             masking = CASE WHEN $10 THEN $11 ELSE masking END,
             mappings = coalesce($12, mappings),
             updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(name)
    .bind(change.description)
    .bind(inputs)
    .bind(secret_inputs)
    .bind(change.filters.map(Value::from))
    .bind(change.enabled)
    .bind(is_switched_on)
    // It can be another address now.
    .bind(fields.contains(&"inputs"))
    .bind(masking.is_some())
    .bind(masking.flatten().map(|masking| json!(masking)))
    .bind(mappings.map(|mappings| json!(mappings)))
    .execute(&mut *transaction)
    .await?;
    if is_switched_on {
        let job = deliver_job(id, None);
        context.jobs.enqueue_in(&mut transaction, job).await?;
    }
    let detail = json!({"changed": fields});
    log(
        &mut transaction,
        &access,
        "HogFunction",
        id,
        "updated",
        detail,
    )
    .await?;
    transaction.commit().await?;
    let row = find(&context.postgres, team, id).await?;
    let last_day = counts(&context, &[id]).await?.remove(&id);
    Ok(Json(view(&context, row, last_day.unwrap_or_default())))
}

/// The start of a name that is as long as names can be.
fn copy_of(name: &str) -> String {
    let name: String = name.chars().take(390).collect();
    format!("{name} (copy)")
}

/// A copy with the same secrets. It is switched off, or both would send the same.
#[utoipa::path(post, path = "/api/projects/{team_id}/destinations/{id}/duplicate",
    operation_id = "duplicateDestination", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 201, body = DestinationView), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn duplicate(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
) -> Result<(StatusCode, Json<DestinationView>), ApiError> {
    let (team, id) = path(ids)?;
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let old = find(&context.postgres, team, id).await?;
    has_room(&context, team).await?;
    // Unreadable ones have to be entered again, also in the copy.
    let secrets = old.secrets(&context.secrets).unwrap_or_default();
    let new = Uuid::new_v4();
    let mut transaction = context.postgres.begin().await?;
    sqlx::query(
        "INSERT INTO destinations (id, team_id, name, description, template_id, inputs,
             secret_inputs, filters, masking, enabled, created_by, mappings)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, false, $10, $11)",
    )
    .bind(new)
    .bind(team)
    .bind(copy_of(&old.name))
    .bind(old.description)
    .bind(old.template_id)
    .bind(old.inputs)
    .bind(seal(&context.secrets, new, &secrets))
    .bind(old.filters)
    .bind(old.masking)
    .bind(access.user_id)
    .bind(old.mappings)
    .execute(&mut *transaction)
    .await?;
    let detail = json!({"copy_of": id});
    log(
        &mut transaction,
        &access,
        "HogFunction",
        new,
        "created",
        detail,
    )
    .await?;
    transaction.commit().await?;
    let row = find(&context.postgres, team, new).await?;
    let view = view(&context, row, DeliveryCounts::default());
    Ok((StatusCode::CREATED, Json(view)))
}

/// Brings back a deleted one, as it was, with what has waited. After an hour it is gone, as its
/// secrets are not kept longer.
#[utoipa::path(post, path = "/api/projects/{team_id}/destinations/{id}/restore",
    operation_id = "restoreDestination", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = DestinationView), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn restore(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
) -> Result<Json<DestinationView>, ApiError> {
    let (team, id) = path(ids)?;
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    // Others can have been made since it was deleted.
    has_room(&context, team).await?;
    let mut transaction = context.postgres.begin().await?;
    let restored = sqlx::query(
        "UPDATE destinations SET deleted_at = NULL, updated_at = now()
         WHERE id = $1 AND team_id = $2 AND deleted_at > now() - interval '1 hour'",
    )
    .bind(id)
    .bind(team)
    .execute(&mut *transaction)
    .await?;
    if restored.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let job = deliver_job(id, None);
    context.jobs.enqueue_in(&mut transaction, job).await?;
    log(
        &mut transaction,
        &access,
        "HogFunction",
        id,
        "restored",
        json!({}),
    )
    .await?;
    transaction.commit().await?;
    let row = find(&context.postgres, team, id).await?;
    let last_day = counts(&context, &[id]).await?.remove(&id);
    Ok(Json(view(&context, row, last_day.unwrap_or_default())))
}

#[utoipa::path(delete, path = "/api/projects/{team_id}/destinations/{id}",
    operation_id = "deleteDestination", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn delete(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    let (team, id) = path(ids)?;
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let mut transaction = context.postgres.begin().await?;
    // The clean-up takes its secrets after an hour. Until then it can be restored.
    let deleted = sqlx::query(
        "UPDATE destinations SET deleted_at = now()
         WHERE id = $1 AND team_id = $2 AND deleted_at IS NULL",
    )
    .bind(id)
    .bind(team)
    .execute(&mut *transaction)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    log(
        &mut transaction,
        &access,
        "HogFunction",
        id,
        "deleted",
        json!({}),
    )
    .await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// An event as a person can edit it for a test.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct TestEvent {
    #[serde(default)]
    uuid: Option<Uuid>,
    event: String,
    #[serde(default)]
    distinct_id: String,
    #[serde(default)]
    timestamp: Option<DateTime<Utc>>,
    #[serde(default)]
    #[schema(value_type = Object)]
    properties: Map<String, Value>,
    #[serde(default)]
    person: TestPerson,
}

#[derive(Debug, Default, Serialize, Deserialize, ToSchema)]
struct TestPerson {
    #[serde(default)]
    id: Option<Uuid>,
    #[serde(default)]
    #[schema(value_type = Object)]
    properties: Map<String, Value>,
}

impl From<events::Event> for TestEvent {
    fn from(event: events::Event) -> Self {
        Self {
            uuid: Some(event.uuid),
            event: event.event,
            distinct_id: event.distinct_id,
            timestamp: Some(event.timestamp),
            properties: event.properties,
            person: TestPerson {
                id: Some(event.person_id),
                properties: event.person_properties,
            },
        }
    }
}

impl From<TestEvent> for events::Event {
    fn from(event: TestEvent) -> Self {
        let now = Utc::now();
        Self {
            uuid: event.uuid.unwrap_or_else(Uuid::new_v4),
            event: event.event,
            distinct_id: event.distinct_id,
            timestamp: event.timestamp.unwrap_or(now),
            properties: event.properties,
            elements_chain: String::new(),
            person_id: event.person.id.unwrap_or_default(),
            person_created_at: now,
            person_properties: event.person.properties,
            groups: Default::default(),
        }
    }
}

/// The newest events that match, without the first `skip` of them. Without one, an example.
/// The second value says which of the two it is.
async fn newest(
    context: &Context,
    team: TeamId,
    filter: &Filter,
    mut skip: usize,
) -> Result<(Stored, bool), ApiError> {
    let names = filter.names();
    let latest = events::latest(&context.clickhouse, team, names.as_ref()).await;
    let latest = latest.map_err(unavailable)?;
    let persons = latest.iter().map(|one| one.event.person_id).collect();
    let members: Members = filters::members(context, team, &filter.cohorts(), &persons).await?;
    for one in latest {
        if internal::is_internal(&one.event.event) || one.is_too_large() {
            continue;
        }
        let turn = one.turn(false).await;
        let fits = filter.matches(&one.read(), &members);
        drop(turn);
        if fits && skip == 0 {
            return Ok((one, false));
        }
        skip = skip.saturating_sub(usize::from(fits));
    }
    let name = names.as_ref().and_then(|names| names.first());
    let example = match name {
        Some(name) if internal::is_internal(name) => internal::example(name),
        name => events::example(name.map(String::as_str)),
    };
    Ok((example.into(), true))
}

#[derive(Debug, Deserialize, ToSchema)]
struct SampleQuery {
    #[serde(default)]
    #[schema(value_type = Object)]
    filters: Map<String, Value>,
    /// To get another one: how many of the newest to pass over.
    #[serde(default)]
    skip: usize,
}

#[derive(Debug, Serialize, ToSchema)]
struct Sample {
    event: TestEvent,
    /// No event of the last 7 days matches the filters, or `skip` is larger than their number.
    is_example: bool,
}

/// An event that fits the filters, to edit it and test with it.
#[utoipa::path(post, path = "/api/projects/{team_id}/destinations/sample",
    operation_id = "sampleDestinationEvent", tag = TAG, params(("team_id" = i64, Path)),
    request_body = SampleQuery,
    responses((status = 200, body = Sample), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn sample(
    State(context): State<Context>,
    headers: HeaderMap,
    team: Result<Path<TeamId>, PathRejection>,
    body: Body,
) -> Result<Json<Sample>, ApiError> {
    let team = path(team)?;
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let input: SampleQuery = read(body)?;
    let filter = check_filters(&context, &access, &input.filters).await?;
    let (found, is_example) = newest(&context, team, &filter, input.skip).await?;
    let _turn = found.turn(false).await;
    Ok(Json(Sample {
        event: found.read().into(),
        is_example,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
struct DestinationTest {
    /// A saved one, whose secrets are used where none are given.
    id: Option<Uuid>,
    template_id: String,
    #[serde(default)]
    #[schema(value_type = Object)]
    inputs: Map<String, Value>,
    #[serde(default)]
    #[schema(value_type = Object)]
    filters: Map<String, Value>,
    #[serde(default)]
    mappings: Vec<Mapping>,
    /// The newest one that fits the filters, if this is absent.
    event: Option<TestEvent>,
    /// Only says what would be sent.
    #[serde(default)]
    pretend: bool,
}

#[derive(Debug, Serialize, ToSchema)]
struct TestResult {
    ok: bool,
    error: Option<String>,
    status_code: Option<u16>,
    /// Start of the answer.
    answer: String,
    /// The event that was sent.
    event: String,
    /// No event of the last 7 days matches the filters, so this one was made up.
    is_example: bool,
    /// The event does not fit the filters. Nothing was sent.
    is_skipped: bool,
    /// Nothing was sent, as asked.
    is_pretended: bool,
    request: Option<SentMessage>,
}

/// Sends an event that is given, or the newest that matches, without saving anything.
#[utoipa::path(post, path = "/api/projects/{team_id}/destinations/test",
    operation_id = "testDestination", tag = TAG, params(("team_id" = i64, Path)),
    request_body = DestinationTest,
    responses((status = 200, body = TestResult), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn test(
    State(context): State<Context>,
    headers: HeaderMap,
    team: Result<Path<TeamId>, PathRejection>,
    body: Body,
) -> Result<Json<TestResult>, ApiError> {
    let team = path(team)?;
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let input: DestinationTest = read(body)?;
    let template = template(&input.template_id)?;
    let old = match input.id {
        Some(id) => Some(find(&context.postgres, team, id).await?),
        None => None,
    };
    let old = old.filter(|old| old.template_id == template.id);
    let (mut inputs, secrets) = prepare(&context, &template, input.inputs, old.as_ref())?;
    inputs.extend(secrets);
    let filter = check_filters(&context, &access, &input.filters).await?;
    let mappings = check_mappings(&context, &access, &template, input.mappings).await?;
    let contents = contents(&context, &access.team, mappings).await;
    let contents = contents.map_err(|error| match error {
        FilterError::Wrong(detail) => ApiError::invalid("mappings", detail),
        FilterError::Database(error) => error,
    })?;

    let (event, is_example) = match input.event {
        Some(event) => (events::Event::from(event).into(), false),
        None => newest(&context, team, &filter, 0).await?,
    };
    // Its own newest one fits, but somebody can have changed the one that is given.
    let fits = {
        let persons = [event.event.person_id].into_iter().collect();
        let members: Members =
            filters::members(&context, team, &filter.cohorts(), &persons).await?;
        let _turn = event.turn(false).await;
        is_example || event.is_too_large() || filter.matches(&event.read(), &members)
    };

    let (id, title) = old.map_or((Uuid::new_v4(), "Test".into()), |old| (old.id, old.name));
    // For people to read, without the secrets.
    let shown = Plan::new(
        access.team.clone(),
        id,
        title.clone(),
        template.clone(),
        masked(&template, &inputs),
        contents.clone(),
    );
    let shown = shown.preview(&context, &event).await;
    let mut result = TestResult {
        ok: false,
        error: None,
        status_code: None,
        answer: String::new(),
        event: event.event.event.clone(),
        is_example,
        is_skipped: !fits,
        is_pretended: input.pretend,
        request: None,
    };
    if !fits {
        let why = "The event does not fit the filters, so nothing was sent.";
        result.error = Some(why.into());
        return Ok(Json(result));
    }
    match shown {
        Ok(message) => result.request = Some(message.into()),
        Err(why) => {
            result.error = Some(why);
            return Ok(Json(result));
        }
    }
    if input.pretend {
        result.ok = true;
        return Ok(Json(result));
    }
    let plan = Plan::new(access.team.clone(), id, title, template, inputs, contents);
    let outcome = plan.send(&context, &event).await;
    let outcome: Outcome = outcome.unwrap_or_else(|why| Failure::lasting(why).into());
    result.ok = outcome.error.is_none();
    result.error = outcome.error.map(|error| error.message);
    result.status_code = outcome.status_code;
    result.answer = outcome.body;
    Ok(Json(result))
}

/// What a test has sent, or would send. Secrets are not in it.
#[derive(Debug, Serialize, ToSchema)]
struct SentMessage {
    /// Absent for a mail.
    method: Option<String>,
    /// The address, or the people who get the mail.
    to: String,
    /// Pairs of a name and a value.
    #[schema(value_type = Vec<Vec<String>>)]
    headers: Vec<(String, String)>,
    body: String,
}

impl From<Message> for SentMessage {
    fn from(message: Message) -> Self {
        match message {
            Message::Http(request) => Self {
                method: Some(request.method),
                to: request.url,
                headers: request.headers,
                body: request.body,
            },
            Message::Mail(letter) => Self {
                method: None,
                to: letter.to.join(", "),
                headers: vec![("Subject".into(), letter.subject)],
                body: letter.text,
            },
        }
    }
}

const HIDDEN: &str = "(secret)";

/// The inputs with another text in the place of each secret.
fn masked(template: &Template, inputs: &Inputs) -> Inputs {
    let mut shown = inputs.clone();
    for field in template.inputs.iter().filter(|field| field.secret) {
        let hidden = match shown.get(field.key) {
            // It would be read as a key, and its signature shows nothing.
            _ if field.key == "signing_secret" => Value::Null,
            Some(Value::Object(items)) => {
                let items = items.keys().map(|key| (key.clone(), json!(HIDDEN)));
                Value::Object(items.collect())
            }
            Some(Value::Null) | None => continue,
            Some(_) => json!(HIDDEN),
        };
        shown.insert(field.key.to_owned(), hidden);
    }
    shown
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
struct DeliveryView {
    id: i64,
    event_uuid: Uuid,
    event: String,
    event_timestamp: DateTime<Utc>,
    /// Absent for events of the server itself, and for old ones.
    distinct_id: Option<String>,
    /// `pending`, `sent`, `failed`, or `skipped` if the event was deleted or is too large.
    status: String,
    attempts: i32,
    /// Of the next attempt, if it is pending.
    next_at: DateTime<Utc>,
    status_code: Option<i32>,
    error: Option<String>,
    duration_ms: Option<i32>,
    created_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, ToSchema)]
struct DeliveryPage {
    results: Vec<DeliveryView>,
    /// Pass as `before` for the next page.
    next: Option<i64>,
    count: Option<i64>,
}

/// Which deliveries.
#[derive(Debug, Default, Deserialize, Serialize, ToSchema)]
#[serde(default)]
struct DeliveryFilter {
    /// `pending`, `sent`, `failed` or `skipped`, or several with commas between them.
    status: Option<String>,
    /// When the event came: `-24h`, a date, or a time.
    date_from: Option<String>,
    date_to: Option<String>,
    /// Distinct id.
    person: Option<String>,
    /// The id of a delivery or of an event, or a part of the name of the event or of the error.
    search: Option<String>,
}

/// The place of a delivery in [`DeliveryFilter`], from `$2` on. `$1` is the destination.
const WANTED: &str = "destination_id = $1
    AND ($2::text[] IS NULL OR status = ANY($2))
    AND ($3::timestamptz IS NULL OR created_at >= $3)
    AND ($4::timestamptz IS NULL OR created_at <= $4)
    AND ($5::text IS NULL OR distinct_id = $5)
    AND ($6::text IS NULL OR id::text = $6 OR event_uuid::text = lower($6)
        OR event ILIKE $7 OR error ILIKE $7)";

struct Wanted {
    states: Option<Vec<String>>,
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
    person: Option<String>,
    search: Option<String>,
    pattern: Option<String>,
}

impl DeliveryFilter {
    fn read(self, team: &Team) -> Result<Wanted, ApiError> {
        let given = |text: Option<String>| {
            let text = text.map(|text| text.trim().to_owned());
            text.filter(|text| !text.is_empty())
        };
        let states = given(self.status)
            .map(|states| -> Vec<String> { states.split(',').map(str::to_owned).collect() });
        let choices = ["pending", "sent", "failed", "skipped"];
        let is_known = |state: &String| choices.contains(&state.as_str());
        if states.as_ref().is_some_and(|all| !all.iter().all(is_known)) {
            let detail = "This is not one of the choices.";
            return Err(ApiError::invalid("status", detail));
        }
        let (from, to) = times(team, self.date_from.as_deref(), self.date_to.as_deref())?;
        let search = given(self.search);
        Ok(Wanted {
            states,
            from,
            to,
            person: given(self.person),
            pattern: search.as_deref().map(contains_pattern),
            search,
        })
    }
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(default)]
#[into_params(parameter_in = Query)]
struct DeliveryQuery {
    /// `pending`, `sent`, `failed` or `skipped`, or several with commas between them.
    status: Option<String>,
    /// When the event came: `-24h`, a date, or a time.
    date_from: Option<String>,
    date_to: Option<String>,
    /// Distinct id.
    person: Option<String>,
    /// The id of a delivery or of an event, or a part of the name of the event or of the error.
    search: Option<String>,
    before: Option<i64>,
    /// Also says how many there are in all.
    count: bool,
}

/// What was sent, newest first. Kept for 7 days.
#[utoipa::path(get, path = "/api/projects/{team_id}/destinations/{id}/deliveries",
    operation_id = "listDeliveries", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), DeliveryQuery),
    responses((status = 200, body = DeliveryPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn deliveries(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
    filter: Result<Query<DeliveryQuery>, QueryRejection>,
) -> Result<Json<DeliveryPage>, ApiError> {
    const PAGE: usize = 100;
    let (team, id) = path(ids)?;
    let access = context
        .auth
        .team(&headers, team, Scope::read(SCOPE))
        .await?;
    find(&context.postgres, team, id).await?;
    let input = query(filter)?;
    let wanted = DeliveryFilter {
        status: input.status,
        date_from: input.date_from,
        date_to: input.date_to,
        person: input.person,
        search: input.search,
    };
    let wanted = wanted.read(&access.team)?;
    let sql = format!(
        "SELECT id, event_uuid, event, event_timestamp, distinct_id, status, attempts, next_at,
             status_code, error, duration_ms, created_at, finished_at
         FROM destination_deliveries
         WHERE {WANTED} AND ($8::bigint IS NULL OR id < $8) ORDER BY id DESC LIMIT $9"
    );
    let results: Vec<DeliveryView> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .bind(&wanted.states)
        .bind(wanted.from)
        .bind(wanted.to)
        .bind(&wanted.person)
        .bind(&wanted.search)
        .bind(&wanted.pattern)
        .bind(input.before)
        .bind(PAGE as i64)
        .fetch_all(&context.postgres)
        .await?;
    let count = match input.count {
        true => {
            let sql = format!("SELECT count(*) FROM destination_deliveries WHERE {WANTED}");
            let count = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
                .bind(id)
                .bind(&wanted.states)
                .bind(wanted.from)
                .bind(wanted.to)
                .bind(&wanted.person)
                .bind(&wanted.search)
                .bind(&wanted.pattern)
                .fetch_one(&context.postgres)
                .await?;
            Some(count)
        }
        false => None,
    };
    let next = (results.len() == PAGE).then(|| results.last().map(|last| last.id));
    Ok(Json(DeliveryPage {
        results,
        next: next.flatten(),
        count,
    }))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
struct RetryDeliveries {
    ids: Option<Vec<i64>>,
    /// Instead of `ids`: all of these that are not waiting anyway. All that failed, if both are
    /// absent.
    filter: Option<DeliveryFilter>,
}

#[derive(Debug, Serialize, ToSchema)]
struct Retried {
    count: u64,
}

/// Sends events again.
#[utoipa::path(post, path = "/api/projects/{team_id}/destinations/{id}/deliveries/retry",
    operation_id = "retryDeliveries", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = RetryDeliveries,
    responses((status = 200, body = Retried), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn retry(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
    body: Body,
) -> Result<Json<Retried>, ApiError> {
    let (team, id) = path(ids)?;
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let input: RetryDeliveries = read(body)?;
    let filter = input.filter.unwrap_or_else(|| DeliveryFilter {
        status: input.ids.is_none().then(|| "failed".into()),
        ..DeliveryFilter::default()
    });
    let wanted = filter.read(&access.team)?;
    if !find(&context.postgres, team, id).await?.enabled {
        return Err(ApiError::Conflict(
            "The destination is switched off.".into(),
        ));
    }
    let mut transaction = context.postgres.begin().await?;
    let sql = format!(
        "UPDATE destination_deliveries SET status = 'pending', attempts = 0, next_at = now(),
             finished_at = NULL
         WHERE {WANTED} AND ($8::bigint[] IS NULL OR id = ANY($8))
             AND (status <> 'pending' OR $8 IS NOT NULL)"
    );
    let changed = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .bind(wanted.states)
        .bind(wanted.from)
        .bind(wanted.to)
        .bind(wanted.person)
        .bind(wanted.search)
        .bind(wanted.pattern)
        .bind(input.ids)
        .execute(&mut *transaction)
        .await?;
    let job = deliver_job(id, None);
    context.jobs.enqueue_in(&mut transaction, job).await?;
    transaction.commit().await?;
    Ok(Json(Retried {
        count: changed.rows_affected(),
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MetricQuery {
    /// `-7d` if left out.
    date_from: Option<String>,
    date_to: Option<String>,
    /// `hour`, `day` (if left out) or `week`, in the time zone of the project.
    interval: Option<String>,
}

impl MetricQuery {
    /// From, to, and the unit.
    pub fn read(self, team: &Team) -> Result<(DateTime<Utc>, DateTime<Utc>, String), ApiError> {
        let interval = self.interval.unwrap_or_else(|| "day".into());
        if !["hour", "day", "week"].contains(&interval.as_str()) {
            return Err(ApiError::invalid("interval", "Must be hour, day or week."));
        }
        let from = self.date_from.as_deref().unwrap_or("-7d");
        let (from, to) = times(team, Some(from), self.date_to.as_deref())?;
        let first = DateTime::from_timestamp(0, 0).unwrap_or_default();
        Ok((from.unwrap_or(first), to.unwrap_or_else(Utc::now), interval))
    }
}

/// Times without deliveries are left out.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
struct MetricPoint {
    at: DateTime<Utc>,
    sent: i64,
    failed: i64,
    skipped: i64,
    pending: i64,
}

/// How many events were sent, by the time when they came. Kept for 400 days.
#[utoipa::path(get, path = "/api/projects/{team_id}/destinations/{id}/metrics",
    operation_id = "getDestinationMetrics", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), MetricQuery),
    responses((status = 200, body = Vec<MetricPoint>), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn metrics(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
    filter: Result<Query<MetricQuery>, QueryRejection>,
) -> Result<Json<Vec<MetricPoint>>, ApiError> {
    let (team, id) = path(ids)?;
    let access = context
        .auth
        .team(&headers, team, Scope::read(SCOPE))
        .await?;
    find(&context.postgres, team, id).await?;
    let (from, to, interval) = query(filter)?.read(&access.team)?;
    let points = sqlx::query_as(
        "SELECT date_trunc($4, at, $5) AS at,
             coalesce(sum(count) FILTER (WHERE status = 'sent'), 0)::bigint AS sent,
             coalesce(sum(count) FILTER (WHERE status = 'failed'), 0)::bigint AS failed,
             coalesce(sum(count) FILTER (WHERE status = 'skipped'), 0)::bigint AS skipped,
             coalesce(sum(count) FILTER (WHERE status = 'pending'), 0)::bigint AS pending
         FROM (SELECT hour AS at, status, count FROM destination_hours
                 WHERE destination_id = $1 AND hour >= $2 AND hour <= $3
             UNION ALL SELECT created_at, status, 1 FROM destination_deliveries
                 WHERE destination_id = $1 AND created_at >= $2 AND created_at <= $3) AS counted
         GROUP BY 1 ORDER BY 1 LIMIT 5000",
    )
    .bind(id)
    .bind(from)
    .bind(to)
    .bind(interval)
    .bind(zone(&access.team))
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(points))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_of_an_address() {
        for (old, new, stays) in [
            ("https://a.example/x", "https://a.example/y?z=1", true),
            ("https://a.example/x", "HTTPS://A.example:443/x", true),
            (
                "https://a.example/x",
                "https://a.example/{event.uuid}",
                true,
            ),
            ("http://a.example/x", "http://a.example/y", true),
            ("https://{event.event}/", "https://{event.event}/", true),
            ("https://{event.event}/", "https://{event.event}/x", false),
            ("http://a.example/x", "https://a.example/x", false),
            ("https://a.example/x", "https://b.example/x", false),
            ("https://a.example/x", "https://a.example:8443/x", false),
            (
                "https://a.example/x",
                "https://b.example\\@a.example/x",
                false,
            ),
            (
                "https://a.example/x",
                "https://{event.event}@a.example/x",
                false,
            ),
            (
                "https://a.example/x",
                "https://a.example{event.event}/x",
                false,
            ),
            ("http://a.example/x", "http:b.example://a.example/x", false),
            ("http://a.example/x", "https:b.example://a.example/x", false),
            ("http://a.example/x", "", false),
            (
                "https://a.example/x",
                r"https://a.example\}@b.example/x",
                false,
            ),
            (
                "https://a.example/x",
                r"https://a.example\{x}@b.example/x",
                false,
            ),
            (r"https://a.example/\{x}", r"https://a.example/\{x}", true),
        ] {
            let inputs = json!({"url": new});
            let same = stays_on_server(inputs.as_object().unwrap(), &json!({"url": old}));
            assert_eq!(same, stays, "{old} to {new}");
        }
    }
}
