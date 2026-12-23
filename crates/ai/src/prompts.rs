//! Prompts with versions, in PostHog's paths. Its SDKs fetch them by name.

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

const MAX_BYTES: usize = 1_000_000;

pub fn routes() -> OpenApiRouter<Context> {
    let base = "/api/projects/{team_id}/llm_prompts";
    let mut router = OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(read, publish))
        .routes(routes!(versions))
        .routes(routes!(archive));
    // Without the slash, and the older address, which the SDKs use.
    for base in [base, "/api/environments/{team_id}/llm_prompts"] {
        let name = format!("{base}/name/{{name}}");
        router = router
            .route(base, get(list).post(create))
            .route(&name, get(read).patch(publish))
            .route(&format!("{name}/versions"), get(versions))
            .route(&format!("{name}/archive"), post(archive));
    }
    let base = "/api/environments/{team_id}/llm_prompts";
    router
        .route(&format!("{base}/"), get(list).post(create))
        .route(&format!("{base}/name/{{name}}/"), get(read).patch(publish))
        .route(&format!("{base}/name/{{name}}/versions/"), get(versions))
        .route(&format!("{base}/name/{{name}}/archive/"), post(archive))
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
struct Prompt {
    id: Uuid,
    name: String,
    /// Text, or a list of messages.
    #[schema(value_type = Object)]
    prompt: Value,
    version: i32,
    latest_version: i32,
    is_latest: bool,
    version_description: Option<String>,
    /// E-mail address.
    created_by: Option<String>,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
struct PromptList {
    count: usize,
    next: Option<String>,
    previous: Option<String>,
    results: Vec<Prompt>,
}

#[derive(Debug, Deserialize, ToSchema)]
struct NewPrompt {
    /// Letters, digits, `-` and `_`.
    name: String,
    #[schema(value_type = Object)]
    prompt: Value,
    version_description: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
struct NewVersion {
    #[schema(value_type = Object)]
    prompt: Value,
    /// The version that was edited. If there is a newer one by now, nothing is saved.
    base_version: i32,
    version_description: Option<String>,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Which {
    /// The newest if left out.
    version: Option<i32>,
    /// Project token. Needed when the project in the path is `@current`.
    token: Option<String>,
}

async fn access(
    context: &Context,
    headers: &HeaderMap,
    team: &str,
    token: Option<&str>,
    write: bool,
) -> Result<TeamAccess, ApiError> {
    let object = "llm_prompt";
    let scope = Scope { object, write };
    if team == "@current" {
        return context.auth.sdk(headers, token, scope).await;
    }
    let team = team.parse().map_err(|_| ApiError::NotFound)?;
    context.auth.team(headers, TeamId(team), scope).await
}

fn body<T>(body: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    let body = body.map_err(|error| ApiError::Invalid {
        code: "invalid_input",
        detail: error.body_text(),
        attr: None,
    })?;
    Ok(body.0)
}

fn check(prompt: &Value) -> Result<(), ApiError> {
    let text = prompt.to_string();
    let invalid = |text: &str| Err(ApiError::invalid("prompt", text));
    match prompt {
        Value::String(text) if text.trim().is_empty() => invalid("Write something."),
        Value::String(_) | Value::Array(_) | Value::Object(_) if text.len() > MAX_BYTES => {
            invalid("The prompt is over 1 MB.")
        }
        // Postgres cannot store NUL.
        _ if text.contains("\\u0000") => invalid("The prompt has a NUL character."),
        Value::String(_) | Value::Array(_) | Value::Object(_) => Ok(()),
        _ => invalid("Must be a text or a list of messages."),
    }
}

const COLUMNS: &str = "p.id, p.name, p.prompt, p.version, \
    max(p.version) OVER (PARTITION BY p.name) AS latest_version, \
    p.version = max(p.version) OVER (PARTITION BY p.name) AS is_latest, \
    p.description AS version_description, u.email AS created_by, p.created_at";

async fn select(
    connection: &mut sqlx::PgConnection,
    team: TeamId,
    name: Option<&str>,
    version: Option<i32>,
    newest: bool,
) -> Result<Vec<Prompt>, ApiError> {
    let sql = format!(
        "SELECT * FROM (SELECT {COLUMNS} FROM ai_prompts p LEFT JOIN users u ON u.id = p.created_by \
             WHERE p.team_id = $1 AND p.archived_at IS NULL AND ($2::text IS NULL OR p.name = $2)) all_versions \
         WHERE ($3::int IS NULL OR version = $3) AND (NOT $4 OR is_latest) \
         ORDER BY name, version DESC LIMIT 1000"
    );
    let rows = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(team)
        .bind(name)
        .bind(version)
        .bind(newest)
        .fetch_all(connection)
        .await?;
    Ok(rows)
}

fn page(results: Vec<Prompt>) -> Json<PromptList> {
    Json(PromptList {
        count: results.len(),
        next: None,
        previous: None,
        results,
    })
}

/// All prompts, each in its newest version.
#[utoipa::path(get, path = "/api/projects/{team_id}/llm_prompts/", operation_id = "listAiPrompts",
    params(("team_id" = i64, Path)),
    responses((status = 200, body = PromptList), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn list(
    State(context): State<Context>,
    Path(team): Path<String>,
    query: Result<Query<Which>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<PromptList>, ApiError> {
    let which = query.map(|query| query.0).unwrap_or_default();
    let access = access(&context, &headers, &team, which.token.as_deref(), false).await?;
    let mut connection = context.postgres.acquire().await?;
    let prompts = select(&mut connection, access.team.id, None, None, true).await?;
    Ok(page(prompts))
}

/// Adds a prompt.
#[utoipa::path(post, path = "/api/projects/{team_id}/llm_prompts/", operation_id = "createAiPrompt",
    params(("team_id" = i64, Path)), request_body = NewPrompt,
    responses((status = 201, body = Prompt), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn create(
    State(context): State<Context>,
    Path(team): Path<String>,
    headers: HeaderMap,
    input: Result<Json<NewPrompt>, JsonRejection>,
) -> Result<(StatusCode, Json<Prompt>), ApiError> {
    let access = access(&context, &headers, &team, None, true).await?;
    let new = body(input)?;
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if new.name.is_empty() || new.name.len() > 255 || !new.name.chars().all(allowed) {
        let text = "Use only letters, digits, - and _, at most 255.";
        return Err(ApiError::invalid("name", text));
    }
    check(&new.prompt)?;
    let description = new.version_description;
    let added = insert(&context, &access, &new.name, 1, &new.prompt, description).await?;
    let prompt = added.ok_or_else(|| {
        ApiError::invalid("name", "There is a prompt with this name already.")
    })?;
    Ok((StatusCode::CREATED, Json(prompt)))
}

/// `None` if this version exists.
async fn insert(
    context: &Context,
    access: &TeamAccess,
    name: &str,
    version: i32,
    prompt: &Value,
    description: Option<String>,
) -> Result<Option<Prompt>, ApiError> {
    let description = description.map(|text| text.replace('\0', ""));
    let description = description.filter(|text| !text.trim().is_empty());
    if description.as_ref().is_some_and(|text| text.chars().count() > 400) {
        let text = "Must be at most 400 characters.";
        return Err(ApiError::invalid("version_description", text));
    }
    let mut transaction = context.postgres.begin().await?;
    let added = sqlx::query(
        "INSERT INTO ai_prompts (team_id, name, version, prompt, description, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (team_id, name, version) WHERE archived_at IS NULL DO NOTHING",
    )
    .bind(access.team.id)
    .bind(name)
    .bind(version)
    .bind(prompt)
    .bind(description)
    .bind(access.user_id)
    .execute(&mut *transaction)
    .await?;
    if added.rows_affected() == 0 {
        return Ok(None);
    }
    let team = access.team.id;
    let rows = select(&mut transaction, team, Some(name), Some(version), false).await?;
    transaction.commit().await?;
    Ok(rows.into_iter().next())
}

/// One prompt, in its newest or in a given version.
#[utoipa::path(get, path = "/api/projects/{team_id}/llm_prompts/name/{name}/",
    operation_id = "getAiPrompt",
    params(("team_id" = i64, Path), ("name" = String, Path), Which),
    responses((status = 200, body = Prompt), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn read(
    State(context): State<Context>,
    Path((team, name)): Path<(String, String)>,
    query: Result<Query<Which>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<Prompt>, ApiError> {
    let which = query.map_err(|error| ApiError::invalid("version", error.body_text()))?;
    let access = access(&context, &headers, &team, which.token.as_deref(), false).await?;
    let mut connection = context.postgres.acquire().await?;
    let (team, version) = (access.team.id, which.version);
    let newest = version.is_none();
    let rows = select(&mut connection, team, Some(&name), version, newest).await?;
    rows.into_iter().next().map(Json).ok_or(ApiError::NotFound)
}

/// All versions of a prompt, the newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/llm_prompts/name/{name}/versions/",
    operation_id = "listAiPromptVersions",
    params(("team_id" = i64, Path), ("name" = String, Path)),
    responses((status = 200, body = PromptList), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn versions(
    State(context): State<Context>,
    Path((team, name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<PromptList>, ApiError> {
    let access = access(&context, &headers, &team, None, false).await?;
    let mut connection = context.postgres.acquire().await?;
    let rows = select(&mut connection, access.team.id, Some(&name), None, false).await?;
    if rows.is_empty() {
        return Err(ApiError::NotFound);
    }
    Ok(page(rows))
}

/// Publishes a new version.
#[utoipa::path(patch, path = "/api/projects/{team_id}/llm_prompts/name/{name}/",
    operation_id = "publishAiPrompt",
    params(("team_id" = i64, Path), ("name" = String, Path)), request_body = NewVersion,
    responses((status = 200, body = Prompt), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody)))]
async fn publish(
    State(context): State<Context>,
    Path((team, name)): Path<(String, String)>,
    headers: HeaderMap,
    input: Result<Json<NewVersion>, JsonRejection>,
) -> Result<Json<Prompt>, ApiError> {
    let access = access(&context, &headers, &team, None, true).await?;
    let new = body(input)?;
    check(&new.prompt)?;
    let latest: Option<i32> = sqlx::query_scalar(
        "SELECT max(version) FROM ai_prompts \
         WHERE team_id = $1 AND name = $2 AND archived_at IS NULL",
    )
    .bind(access.team.id)
    .bind(&name)
    .fetch_one(&context.postgres)
    .await?;
    let latest = latest.ok_or(ApiError::NotFound)?;
    let conflict = || ApiError::Conflict("Somebody else has published a newer version.".into());
    if latest != new.base_version {
        return Err(conflict());
    }
    let description = new.version_description;
    let added = insert(&context, &access, &name, latest + 1, &new.prompt, description).await?;
    added.map(Json).ok_or_else(conflict)
}

/// Takes a prompt away with all its versions. Programs that fetch it get 404.
#[utoipa::path(post, path = "/api/projects/{team_id}/llm_prompts/name/{name}/archive/",
    operation_id = "archiveAiPrompt",
    params(("team_id" = i64, Path), ("name" = String, Path)),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn archive(
    State(context): State<Context>,
    Path((team, name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, &team, None, true).await?;
    let done = sqlx::query(
        "UPDATE ai_prompts SET archived_at = now() \
         WHERE team_id = $1 AND name = $2 AND archived_at IS NULL",
    )
    .bind(access.team.id)
    .bind(&name)
    .execute(&context.postgres)
    .await?;
    match done.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}
