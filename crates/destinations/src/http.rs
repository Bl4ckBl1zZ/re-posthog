//! The API for destinations.

use std::collections::BTreeMap;

use app_core::activity;
use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::with_slash;
use app_core::ids::TeamId;
use app_core::outgoing::{Failure, Outcome};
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

use crate::deliver::Plan;
use crate::events;
use crate::filters::{self, Filter, FilterError, Members, unavailable};
use crate::internal;
use crate::store::{COLUMNS, Destination, deliver_job, seal};
use crate::templates::{self, Template};

const SCOPE: &str = "hog_function";
const TAG: &str = "destinations";
const MOST: i64 = 200;
const MAX_INPUTS: usize = 256 << 10;

pub fn routes() -> OpenApiRouter<Context> {
    let endpoints = [
        routes!(list_templates),
        routes!(list, create),
        routes!(test),
        routes!(get, update, delete),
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

/// Deliveries of the last 24 hours.
#[derive(Debug, Default, Clone, Serialize, ToSchema)]
pub struct DeliveryCounts {
    sent: i64,
    failed: i64,
    pending: i64,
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
    enabled: bool,
    /// Why it was switched off by itself.
    disabled_reason: Option<String>,
    /// Why one that was moved from PostHog is off, and what to do.
    moved_note: Option<String>,
    /// Failed attempts since the last one that worked.
    failures: i32,
    failing_since: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    last_day: DeliveryCounts,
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
        enabled: row.enabled,
        disabled_reason: row.disabled_reason,
        moved_note: row.moved_note,
        failures: row.failures,
        failing_since: row.failing_since,
        created_at: row.created_at,
        updated_at: row.updated_at,
        last_day,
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
    let views = rows.into_iter().map(|row| {
        let last_day = counts.remove(&row.id).unwrap_or_default();
        view(&context, row, last_day)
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
    enabled: Option<bool>,
}

fn template(id: &str) -> Result<Template, ApiError> {
    let missing = || ApiError::invalid("template_id", "There is no such template.");
    templates::find(id).ok_or_else(missing)
}

/// Where requests with these inputs go: everything before the path.
fn place(inputs: &Map<String, Value>) -> String {
    let url = inputs
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let host = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = host.split(['/', '?', '#']).next().unwrap_or_default();
    format!("{}{host}", url.starts_with("https://")).to_lowercase()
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
        && place(&new) != old.inputs.as_object().map(place).unwrap_or_default()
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
    let id = Uuid::new_v4();
    let mut transaction = context.postgres.begin().await?;
    sqlx::query(
        "INSERT INTO destinations (id, team_id, name, description, template_id, inputs,
             secret_inputs, filters, enabled, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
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
    let mut transaction = context.postgres.begin().await?;
    sqlx::query("SELECT FROM destinations WHERE id = $1 AND team_id = $2 FOR UPDATE")
        .bind(id)
        .bind(team)
        .execute(&mut *transaction)
        .await?;
    let old = find(&mut *transaction, team, id).await?;
    let name = change.name.as_deref().map(check_name).transpose()?;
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
    // Secrets are not kept. The deliveries go with the clean-up.
    let deleted = sqlx::query(
        "UPDATE destinations SET deleted_at = now(), enabled = false, secret_inputs = NULL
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
}

/// Sends the newest event that matches, without saving anything.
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

    let names = filter.names();
    let latest = events::latest(&context.clickhouse, team, names.as_ref()).await;
    let latest = latest.map_err(unavailable)?;
    let persons = latest.iter().map(|one| one.event.person_id).collect();
    let members: Members = filters::members(&context, team, &filter.cohorts(), &persons).await?;
    let mut found = None;
    for one in latest {
        if internal::is_internal(&one.event.event) || one.is_too_large() {
            continue;
        }
        let turn = one.turn(false).await;
        let fits = filter.matches(&one.read(), &members);
        drop(turn);
        if fits {
            found = Some(one);
            break;
        }
    }
    let is_example = found.is_none();
    let name = names.as_ref().and_then(|names| names.first());
    let event = found.unwrap_or_else(|| match name {
        Some(name) if internal::is_internal(name) => internal::example(name).into(),
        name => events::example(name.map(String::as_str)).into(),
    });

    let (id, title) = old.map_or((Uuid::new_v4(), "Test".into()), |old| (old.id, old.name));
    let plan = Plan::new(access.team.clone(), id, title, template, inputs);
    let outcome = plan.send(&context, &event).await;
    let outcome: Outcome = outcome.unwrap_or_else(|why| Failure::lasting(why).into());
    Ok(Json(TestResult {
        ok: outcome.error.is_none(),
        error: outcome.error.map(|error| error.message),
        status_code: outcome.status_code,
        answer: outcome.body,
        event: event.event.event,
        is_example,
    }))
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
struct DeliveryView {
    id: i64,
    event_uuid: Uuid,
    event: String,
    event_timestamp: DateTime<Utc>,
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
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct DeliveryQuery {
    status: Option<String>,
    before: Option<i64>,
}

/// What was sent, newest first. Kept for 7 days.
#[utoipa::path(get, path = "/api/projects/{team_id}/destinations/{id}/deliveries",
    operation_id = "listDeliveries", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), DeliveryQuery),
    responses((status = 200, body = DeliveryPage), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn deliveries(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
    filter: Result<Query<DeliveryQuery>, QueryRejection>,
) -> Result<Json<DeliveryPage>, ApiError> {
    const PAGE: usize = 100;
    let (team, id) = path(ids)?;
    context
        .auth
        .team(&headers, team, Scope::read(SCOPE))
        .await?;
    find(&context.postgres, team, id).await?;
    let filter = query(filter)?;
    let states = ["pending", "sent", "failed", "skipped"];
    if filter
        .status
        .as_deref()
        .is_some_and(|status| !states.contains(&status))
    {
        return Err(ApiError::invalid(
            "status",
            "This is not one of the choices.",
        ));
    }
    let results: Vec<DeliveryView> = sqlx::query_as(
        "SELECT id, event_uuid, event, event_timestamp, status, attempts, next_at, status_code,
             error, duration_ms, created_at, finished_at
         FROM destination_deliveries
         WHERE destination_id = $1 AND ($2::text IS NULL OR status = $2)
             AND ($3::bigint IS NULL OR id < $3)
         ORDER BY id DESC LIMIT $4",
    )
    .bind(id)
    .bind(filter.status)
    .bind(filter.before)
    .bind(PAGE as i64)
    .fetch_all(&context.postgres)
    .await?;
    let next = (results.len() == PAGE).then(|| results.last().map(|last| last.id));
    Ok(Json(DeliveryPage {
        results,
        next: next.flatten(),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
struct RetryDeliveries {
    /// All that failed, if this is absent.
    ids: Option<Vec<i64>>,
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
    context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let input: RetryDeliveries = read(body)?;
    if !find(&context.postgres, team, id).await?.enabled {
        return Err(ApiError::Conflict(
            "The destination is switched off.".into(),
        ));
    }
    let mut transaction = context.postgres.begin().await?;
    let changed = sqlx::query(
        "UPDATE destination_deliveries SET status = 'pending', attempts = 0, next_at = now(),
             finished_at = NULL
         WHERE destination_id = $1
             AND CASE WHEN $2::bigint[] IS NULL THEN status = 'failed' ELSE id = ANY($2) END",
    )
    .bind(id)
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
