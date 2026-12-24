//! Prompts with versions, in PostHog's paths. Its SDKs fetch them by name.

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::{Page, PageQuery, contains_pattern};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{OriginalUri, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse as _, Response};
use axum::routing::{get, post, put};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use crate::references::{self, Reference, refused};

pub const MAX_BYTES: usize = 1_000_000;
/// Of texts in one answer. What does not fit is on the next page.
const MAX_ANSWER: usize = 16_000_000;
const MAX_EDITS: usize = 100;

pub fn routes() -> OpenApiRouter<Context> {
    let base = "/api/projects/{team_id}/llm_prompts";
    let mut router = OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(read, publish))
        .routes(routes!(resolve))
        .routes(routes!(set_label, remove_label))
        .routes(routes!(duplicate))
        .routes(routes!(archived))
        .routes(routes!(restore))
        .routes(routes!(archive));
    // Without the slash, and the older address, which the SDKs use.
    let old = "/api/environments/{team_id}/llm_prompts";
    for (base, slash) in [(base, ""), (old, ""), (old, "/")] {
        let name = format!("{base}/name/{{name}}");
        router = router
            .route(&format!("{base}{slash}"), get(list).post(create))
            .route(&format!("{name}{slash}"), get(read).patch(publish))
            .route(
                &format!("{base}/resolve/name/{{name}}{slash}"),
                get(resolve),
            )
            .route(
                &format!("{name}/labels/{{label}}{slash}"),
                put(set_label).delete(remove_label),
            )
            .route(&format!("{name}/duplicate{slash}"), post(duplicate))
            .route(&format!("{base}/archived{slash}"), get(archived))
            .route(&format!("{name}/restore{slash}"), post(restore))
            .route(&format!("{name}/archive{slash}"), post(archive));
    }
    router.layer(axum::middleware::from_fn(app_core::http::weigh_json))
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
struct Prompt {
    id: Uuid,
    name: String,
    /// Text, or a list of messages. Left out of a list with `content=preview` or `none`.
    #[schema(value_type = Object)]
    #[serde(skip_serializing_if = "Value::is_null")]
    prompt: Value,
    /// The first 160 characters, in a list with `content=preview`.
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt_preview: Option<String>,
    /// The prompts that were put in the place of references.
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    resolved_references: Option<Vec<Reference>>,
    /// Model, temperature and the like.
    #[schema(value_type = Option<Object>)]
    config: Option<Value>,
    version: i32,
    latest_version: i32,
    version_count: i32,
    is_latest: bool,
    version_description: Option<String>,
    /// Labels on this version.
    labels: Vec<String>,
    /// All labels of the prompt, each with the version that has it.
    #[schema(value_type = Vec<PlacedLabel>)]
    all_labels: sqlx::types::Json<Vec<PlacedLabel>>,
    /// `id`, `first_name` and `email`.
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    first_version_created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct PlacedLabel {
    name: String,
    version: i32,
}

/// The newest version of a prompt that was archived.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
struct ArchivedPrompt {
    name: String,
    /// The first 160 characters.
    prompt_preview: String,
    version: i32,
    version_count: i32,
    /// `id`, `first_name` and `email`.
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    created_at: DateTime<Utc>,
    archived_at: DateTime<Utc>,
    /// `false` if there is a prompt with this name again.
    can_restore: bool,
}

#[derive(Debug, Serialize, ToSchema)]
struct PromptList {
    count: i64,
    /// Address of the next page. With many long texts a page has fewer than `limit`.
    next: Option<String>,
    previous: Option<String>,
    results: Vec<Prompt>,
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
struct Label {
    name: String,
    version: i32,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
struct Resolved {
    prompt: Prompt,
    /// The newest first, at most 1000, and fewer if they are long.
    versions: Vec<Prompt>,
    has_more: bool,
    labels: Vec<Label>,
    /// Prompts that contain this one, in the newest version or in one with a label.
    referenced_by: Vec<Reference>,
}

#[derive(Debug, Deserialize, ToSchema)]
struct NewPrompt {
    /// Letters, digits, `-` and `_`.
    name: String,
    #[schema(value_type = Object)]
    prompt: Value,
    #[schema(value_type = Option<Object>)]
    config: Option<Value>,
    version_description: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
struct Edit {
    /// Must be there exactly once.
    old: String,
    new: String,
}

/// Needs `prompt`, `edits` or `config`.
#[derive(Debug, Deserialize, ToSchema)]
struct NewVersion {
    #[schema(value_type = Option<Object>)]
    prompt: Option<Value>,
    /// Changes to the text, instead of `prompt`. At most 100.
    edits: Option<Vec<Edit>>,
    /// Stays as it was if left out. `null` removes it.
    #[serde(default, deserialize_with = "given")]
    #[schema(value_type = Option<Object>)]
    config: Option<Value>,
    /// The version that was edited. If there is a newer one by now, nothing is saved.
    base_version: i32,
    version_description: Option<String>,
}

/// So that `null` is not the same as nothing.
fn given<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(value).map(Some)
}

#[derive(Debug, Deserialize, ToSchema)]
struct LabelVersion {
    version: i32,
}

#[derive(Debug, Deserialize, ToSchema)]
struct NewName {
    new_name: String,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Which {
    /// The newest if left out.
    version: Option<i32>,
    /// The version with this label, such as `production`.
    label: Option<String>,
    /// Project token. Needed when the project in the path is `@current`.
    token: Option<String>,
    /// `false` leaves references to other prompts as they are, for editing.
    resolve: Option<bool>,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Filters {
    /// Part of the name or of the text.
    search: Option<String>,
    /// Only prompts with this label, in that version, with references resolved.
    label: Option<String>,
    /// `full` (as if left out), `preview` or `none`: how much of the text to give.
    content: Option<String>,
    /// Id of a user: only prompts whose newest version is theirs.
    created_by: Option<i64>,
    /// `false` leaves references as they are.
    resolve: Option<bool>,
    /// 1000 at most, and if left out.
    limit: Option<i64>,
    offset: Option<i64>,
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

fn check_name(name: &str) -> Result<(), ApiError> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if name.is_empty() || name.len() > 255 || !name.chars().all(allowed) {
        let text = "Use only letters, digits, - and _, at most 255.";
        return Err(ApiError::invalid("name", text));
    }
    if name.eq_ignore_ascii_case("new") {
        return Err(ApiError::invalid("name", "`new` cannot be used as a name."));
    }
    Ok(())
}

fn check_config(config: Option<Value>) -> Result<Option<Value>, ApiError> {
    let config = config.filter(|config| !config.is_null());
    let Some(value) = &config else {
        return Ok(None);
    };
    let text = value.to_string();
    if !value.is_object() || text.len() > MAX_BYTES || text.contains("\\u0000") {
        let text = "Must be a JSON object of up to 1 MB, such as {\"temperature\": 0}.";
        return Err(ApiError::invalid("config", text));
    }
    Ok(config)
}

const COLUMNS: &str = "p.id, p.name, p.version, \
    max(p.version) OVER (PARTITION BY p.name) AS latest_version, \
    (count(*) OVER (PARTITION BY p.name))::int AS version_count, \
    p.version = max(p.version) OVER (PARTITION BY p.name) AS is_latest, \
    p.description AS version_description, \
    ARRAY(SELECT label FROM ai_prompt_labels l WHERE l.prompt_id = p.id ORDER BY label) AS labels, \
    CASE WHEN u.id IS NOT NULL THEN \
        jsonb_build_object('id', u.id, 'first_name', u.name, 'email', u.email) END AS created_by, \
    (SELECT coalesce(jsonb_agg(jsonb_build_object('name', l.label, 'version', v.version) \
            ORDER BY l.label), '[]') \
        FROM ai_prompt_labels l JOIN ai_prompts v ON v.id = l.prompt_id \
        WHERE l.team_id = p.team_id AND l.prompt_name = p.name) AS all_labels, \
    p.created_at, p.created_at AS updated_at, \
    min(p.created_at) OVER (PARTITION BY p.name) AS first_version_created_at";

/// Which versions of the prompts to read.
#[derive(Clone, Copy)]
enum Pick<'a> {
    All,
    Newest,
    Version(i32),
    Label(&'a str),
}

/// One version of a prompt, with its text.
async fn select(
    connection: &mut sqlx::PgConnection,
    team: TeamId,
    name: &str,
    pick: Pick<'_>,
) -> Result<Option<Prompt>, ApiError> {
    let mut rows = page(connection, team, Some(name), pick, Listed::default()).await?;
    fill(connection, &mut rows.0).await?;
    Ok(rows.0.into_iter().next())
}

struct Listed<'a> {
    search: Option<&'a str>,
    /// Who made the version.
    author: Option<i64>,
    /// With the start of the texts.
    preview: bool,
    limit: i64,
    offset: i64,
}

impl Default for Listed<'_> {
    fn default() -> Self {
        Self {
            search: None,
            author: None,
            preview: false,
            limit: 2,
            offset: 0,
        }
    }
}

/// Versions without text and settings, which [`fill`] reads, and how many there are in all.
async fn page(
    connection: &mut sqlx::PgConnection,
    team: TeamId,
    name: Option<&str>,
    pick: Pick<'_>,
    listed: Listed<'_>,
) -> Result<(Vec<Prompt>, i64), ApiError> {
    let author = listed.author.map_or(String::new(), |id| {
        format!(" AND created_by ->> 'id' = '{id}'")
    });
    let chosen = format!(
        "FROM (SELECT {COLUMNS} FROM ai_prompts p LEFT JOIN users u ON u.id = p.created_by \
             WHERE p.team_id = $1 AND p.archived_at IS NULL AND ($2::text IS NULL OR p.name = $2)) one \
         WHERE ($3::int IS NULL OR version = $3) AND (NOT $4 OR is_latest) \
             AND ($5::text IS NULL OR $5 = ANY(labels)) \
             AND ($6::text IS NULL OR name ILIKE $6 \
                 OR (SELECT t.prompt #>> '{{}}' FROM ai_prompts t WHERE t.id = one.id) ILIKE $6){author}"
    );
    let (version, label) = match pick {
        Pick::Version(version) => (Some(version), None),
        Pick::Label(label) => (None, Some(label)),
        Pick::All | Pick::Newest => (None, None),
    };
    let newest = matches!(pick, Pick::Newest);
    let pattern = listed.search.map(contains_pattern);
    let rows = format!(
        "SELECT listed.*, NULL::jsonb AS config, coalesce((SELECT to_jsonb(left(t.prompt #>> '{{}}', 160)) \
             FROM ai_prompts t WHERE $9 AND t.id = listed.id), 'null') AS prompt \
         FROM (SELECT * {chosen} ORDER BY name, version DESC LIMIT $7 OFFSET $8) listed \
         ORDER BY name, version DESC"
    );
    let rows: Vec<Prompt> = sqlx::query_as(sqlx::AssertSqlSafe(rows))
        .bind(team)
        .bind(name)
        .bind(version)
        .bind(newest)
        .bind(label)
        .bind(&pattern)
        .bind(listed.limit)
        .bind(listed.offset)
        .bind(listed.preview)
        .fetch_all(&mut *connection)
        .await?;
    let shown = i64::try_from(rows.len()).unwrap_or(i64::MAX);
    if shown < listed.limit && (shown > 0 || listed.offset == 0) {
        return Ok((rows, listed.offset + shown));
    }
    let count = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) {chosen}")))
        .bind(team)
        .bind(name)
        .bind(version)
        .bind(newest)
        .bind(label)
        .bind(&pattern)
        .fetch_one(connection)
        .await?;
    Ok((rows, count))
}

/// Reads the texts and settings, and leaves out the rows from where they are too much for
/// one answer.
async fn fill(connection: &mut sqlx::PgConnection, rows: &mut Vec<Prompt>) -> Result<(), ApiError> {
    let mut bytes = 0;
    let mut filled = 0;
    // A text has up to 1 MB, and so have the settings.
    for part in rows.chunks_mut(8) {
        if bytes >= MAX_ANSWER {
            break;
        }
        let ids: Vec<_> = part.iter().map(|one| one.id).collect();
        let texts: Vec<(Uuid, Value, Option<Value>, i32)> = sqlx::query_as(
            "SELECT id, prompt, config, \
                 octet_length(prompt::text) + coalesce(octet_length(config::text), 0) \
             FROM ai_prompts WHERE id = ANY($1)",
        )
        .bind(&ids)
        .fetch_all(&mut *connection)
        .await?;
        for (id, prompt, config, size) in texts {
            bytes += usize::try_from(size).unwrap_or_default();
            if let Some(one) = part.iter_mut().find(|one| one.id == id) {
                one.prompt = prompt;
                one.config = config;
            }
        }
        filled += part.len();
    }
    rows.truncate(filled);
    Ok(())
}

/// All prompts, each in its newest version.
#[utoipa::path(get, path = "/api/projects/{team_id}/llm_prompts/", operation_id = "listAiPrompts",
    params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = PromptList), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody)))]
async fn list(
    State(context): State<Context>,
    Path(team): Path<String>,
    query: Result<Query<Filters>, QueryRejection>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let filters = query.map_err(|error| ApiError::invalid("limit", error.body_text()))?;
    let content = filters.content.as_deref().unwrap_or("full");
    if !["full", "preview", "none"].contains(&content) {
        let text = "Must be full, preview or none.";
        return Err(ApiError::invalid("content", text));
    }
    let mut pages = PageQuery::new(filters.limit.or(Some(1_000)), filters.offset)?;
    let access = access(&context, &headers, &team, filters.token.as_deref(), false).await?;
    let mut connection = context.postgres.acquire().await?;
    let pick = filters.label.as_deref().map_or(Pick::Newest, Pick::Label);
    let listed = Listed {
        search: filters.search.as_deref().filter(|text| !text.is_empty()),
        author: filters.created_by,
        preview: content == "preview",
        limit: pages.limit,
        offset: pages.offset,
    };
    let team = access.team.id;
    let (mut results, count) = page(&mut connection, team, None, pick, listed).await?;
    if content == "full" {
        fill(&mut connection, &mut results).await?;
    }
    let resolves = filters.label.is_some() && filters.resolve != Some(false);
    let mut bytes = 0;
    let mut kept = 0;
    for one in &mut results {
        if bytes >= MAX_ANSWER {
            break;
        }
        kept += 1;
        if content == "full" && resolves {
            match references::assemble(&mut connection, team, &mut one.prompt).await {
                Ok(resolved) => one.resolved_references = Some(resolved),
                Err(broken) => return broken.answer(),
            }
            bytes += one.prompt.as_str().map_or(0, str::len);
        }
        if content == "preview" {
            let start = std::mem::take(&mut one.prompt);
            one.prompt_preview = start.as_str().map(str::to_owned);
        }
    }
    results.truncate(kept);
    if !results.is_empty() {
        let shown = i64::try_from(results.len()).unwrap_or(i64::MAX);
        pages.limit = pages.limit.min(shown);
    }
    let Page {
        count,
        next,
        previous,
        results,
    } = pages.answer(&context, &uri, count, results);
    let list = PromptList {
        count,
        next,
        previous,
        results,
    };
    Ok(Json(list).into_response())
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
    check_name(&new.name)?;
    check(&new.prompt)?;
    let content = Content {
        prompt: new.prompt,
        config: check_config(new.config)?,
        description: new.version_description,
    };
    let added = insert(&context, &access, &new.name, 1, content).await?;
    let prompt = added
        .ok_or_else(|| ApiError::invalid("name", "There is a prompt with this name already."))?;
    Ok((StatusCode::CREATED, Json(prompt)))
}

struct Content {
    prompt: Value,
    config: Option<Value>,
    description: Option<String>,
}

/// `None` if this version exists.
async fn insert(
    context: &Context,
    access: &TeamAccess,
    name: &str,
    version: i32,
    content: Content,
) -> Result<Option<Prompt>, ApiError> {
    let description = content.description.map(|text| text.replace('\0', ""));
    let description = description.filter(|text| !text.trim().is_empty());
    if description
        .as_ref()
        .is_some_and(|text| text.chars().count() > 400)
    {
        let text = "Must be at most 400 characters.";
        return Err(ApiError::invalid("version_description", text));
    }
    let mut transaction = context.postgres.begin().await?;
    references::lock(&mut transaction, access.team.id).await?;
    references::check(&mut transaction, access.team.id, name, &content.prompt).await?;
    let added = sqlx::query(
        "INSERT INTO ai_prompts (team_id, name, version, prompt, config, description, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) \
         ON CONFLICT (team_id, name, version) WHERE archived_at IS NULL DO NOTHING",
    )
    .bind(access.team.id)
    .bind(name)
    .bind(version)
    .bind(content.prompt)
    .bind(content.config)
    .bind(description)
    .bind(access.user_id)
    .execute(&mut *transaction)
    .await?;
    if added.rows_affected() == 0 {
        return Ok(None);
    }
    let team = access.team.id;
    let added = select(&mut transaction, team, name, Pick::Version(version)).await?;
    transaction.commit().await?;
    Ok(added)
}

/// One prompt, in its newest or in a given version, with the prompts that it contains.
#[utoipa::path(get, path = "/api/projects/{team_id}/llm_prompts/name/{name}/",
    operation_id = "getAiPrompt",
    params(("team_id" = i64, Path), ("name" = String, Path), Which),
    responses((status = 200, body = Prompt), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)))]
async fn read(
    State(context): State<Context>,
    Path((team, name)): Path<(String, String)>,
    query: Result<Query<Which>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let which = query.map_err(|error| ApiError::invalid("version", error.body_text()))?;
    let access = access(&context, &headers, &team, which.token.as_deref(), false).await?;
    let mut connection = context.postgres.acquire().await?;
    let pick = match (which.version, &which.label) {
        (Some(_), Some(_)) => {
            let text = "Give a version or a label, not both.";
            return Err(ApiError::invalid("label", text));
        }
        (Some(version), None) => Pick::Version(version),
        (None, Some(label)) => Pick::Label(label),
        (None, None) => Pick::Newest,
    };
    let team = access.team.id;
    let prompt = select(&mut connection, team, &name, pick).await?;
    let mut prompt = prompt.ok_or(ApiError::NotFound)?;
    if which.resolve != Some(false) {
        match references::assemble(&mut connection, team, &mut prompt.prompt).await {
            Ok(resolved) => prompt.resolved_references = Some(resolved),
            Err(broken) => return broken.answer(),
        }
    }
    Ok(Json(prompt).into_response())
}

/// One prompt with its history, its labels and what contains it. References stay as they are.
#[utoipa::path(get, path = "/api/projects/{team_id}/llm_prompts/resolve/name/{name}/",
    operation_id = "resolveAiPrompt",
    params(("team_id" = i64, Path), ("name" = String, Path), Which),
    responses((status = 200, body = Resolved), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn resolve(
    State(context): State<Context>,
    Path((team, name)): Path<(String, String)>,
    query: Result<Query<Which>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<Resolved>, ApiError> {
    let which = query.map_err(|error| ApiError::invalid("version", error.body_text()))?;
    let access = access(&context, &headers, &team, which.token.as_deref(), false).await?;
    let mut connection = context.postgres.acquire().await?;
    let team = access.team.id;
    let listed = Listed {
        limit: 1_000,
        ..Listed::default()
    };
    let (mut versions, count) = page(&mut connection, team, Some(&name), Pick::All, listed).await?;
    fill(&mut connection, &mut versions).await?;
    let pick = match which.version {
        Some(version) => Pick::Version(version),
        None => Pick::Newest,
    };
    let one = select(&mut connection, team, &name, pick).await?;
    let labels = sqlx::query_as(
        "SELECT l.label AS name, p.version, l.updated_at FROM ai_prompt_labels l \
         JOIN ai_prompts p ON p.id = l.prompt_id \
         WHERE l.team_id = $1 AND l.prompt_name = $2 AND p.archived_at IS NULL ORDER BY l.label",
    )
    .bind(team)
    .bind(&name)
    .fetch_all(&mut *connection)
    .await?;
    let referenced_by = references::referenced_by(&mut connection, team, &name).await?;
    Ok(Json(Resolved {
        referenced_by,
        prompt: one.ok_or(ApiError::NotFound)?,
        has_more: i64::try_from(versions.len()).is_ok_and(|shown| shown < count),
        versions,
        labels,
    }))
}

fn check_label(label: &str) -> Result<(), ApiError> {
    let is_end = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let allowed = |c: char| is_end(c) || "._-".contains(c);
    let is_name = label.len() <= 128
        && label.chars().all(allowed)
        && label.starts_with(is_end)
        && label.ends_with(is_end)
        && !label.chars().all(|c| c.is_ascii_digit());
    if label == "latest" {
        let text = "`latest` is always the newest version and cannot be set.";
        return Err(ApiError::invalid("label", text));
    }
    if !is_name {
        let text = "Use lower case letters, digits, dots, - and _, and not only digits.";
        return Err(ApiError::invalid("label", text));
    }
    Ok(())
}

/// Puts a label on a version, and takes it from the one that had it.
#[utoipa::path(put, path = "/api/projects/{team_id}/llm_prompts/name/{name}/labels/{label}/",
    operation_id = "setAiPromptLabel",
    params(("team_id" = i64, Path), ("name" = String, Path), ("label" = String, Path)),
    request_body = LabelVersion,
    responses((status = 200, body = Label), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody)))]
async fn set_label(
    State(context): State<Context>,
    Path((team, name, label)): Path<(String, String, String)>,
    headers: HeaderMap,
    input: Result<Json<LabelVersion>, JsonRejection>,
) -> Result<Response, ApiError> {
    let access = access(&context, &headers, &team, None, true).await?;
    let version = body(input)?.version;
    check_label(&label)?;
    let team = access.team.id;
    let mut transaction = context.postgres.begin().await?;
    references::lock(&mut transaction, team).await?;
    let pick = Pick::Version(version);
    let target = select(&mut transaction, team, &name, pick).await?;
    let target = target.ok_or(ApiError::NotFound)?;
    let parents = with_label(&mut transaction, team, &name, &label).await?;
    if !parents.is_empty()
        && (references::has_references(&target.prompt) || !target.prompt.is_string())
    {
        let text = format!(
            "{} contains this label, so the label can only be on a text that contains no other prompts.",
            parents.join(", ")
        );
        let parents = parents.into();
        return Ok(refused(
            StatusCode::CONFLICT,
            &text,
            "referencing_prompts",
            &parents,
        ));
    }
    references::check_targets(&mut transaction, team, &name, &target.prompt).await?;
    let label: Label = sqlx::query_as(
        "INSERT INTO ai_prompt_labels (team_id, prompt_name, label, prompt_id) \
         SELECT team_id, name, $4, id FROM ai_prompts \
         WHERE team_id = $1 AND name = $2 AND version = $3 AND archived_at IS NULL \
         ON CONFLICT (team_id, prompt_name, label) \
             DO UPDATE SET prompt_id = excluded.prompt_id, updated_at = now() \
         RETURNING label AS name, $3 AS version, updated_at",
    )
    .bind(team)
    .bind(&name)
    .bind(version)
    .bind(&label)
    .fetch_one(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(Json(label).into_response())
}

/// The prompts that contain this one by this label.
async fn with_label(
    connection: &mut sqlx::PgConnection,
    team: TeamId,
    name: &str,
    label: &str,
) -> Result<Vec<String>, ApiError> {
    let mut parents = references::referenced_by(connection, team, name).await?;
    parents.retain(|one| one.label.as_deref() == Some(label));
    let parents = references::names(&parents);
    Ok(parents.into_iter().map(str::to_owned).collect())
}

#[utoipa::path(delete, path = "/api/projects/{team_id}/llm_prompts/name/{name}/labels/{label}/",
    operation_id = "removeAiPromptLabel",
    params(("team_id" = i64, Path), ("name" = String, Path), ("label" = String, Path)),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody)))]
async fn remove_label(
    State(context): State<Context>,
    Path((team, name, label)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let access = access(&context, &headers, &team, None, true).await?;
    let team = access.team.id;
    let mut transaction = context.postgres.begin().await?;
    references::lock(&mut transaction, team).await?;
    let parents = with_label(&mut transaction, team, &name, &label).await?;
    if !parents.is_empty() {
        let text = format!(
            "{} contains this label. Change that first.",
            parents.join(", ")
        );
        let parents = parents.into();
        return Ok(refused(
            StatusCode::CONFLICT,
            &text,
            "referencing_prompts",
            &parents,
        ));
    }
    let done = sqlx::query(
        "DELETE FROM ai_prompt_labels WHERE team_id = $1 AND prompt_name = $2 AND label = $3",
    )
    .bind(team)
    .bind(&name)
    .bind(&label)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    match done.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

/// Copies the newest version to a new prompt.
#[utoipa::path(post, path = "/api/projects/{team_id}/llm_prompts/name/{name}/duplicate/",
    operation_id = "duplicateAiPrompt",
    params(("team_id" = i64, Path), ("name" = String, Path)), request_body = NewName,
    responses((status = 201, body = Prompt), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn duplicate(
    State(context): State<Context>,
    Path((team, name)): Path<(String, String)>,
    headers: HeaderMap,
    input: Result<Json<NewName>, JsonRejection>,
) -> Result<(StatusCode, Json<Prompt>), ApiError> {
    let access = access(&context, &headers, &team, None, true).await?;
    let new_name = body(input)?.new_name;
    check_name(&new_name)?;
    let from = newest(&context, access.team.id, &name).await?;
    let content = Content {
        prompt: from.prompt,
        config: from.config,
        description: None,
    };
    let added = insert(&context, &access, &new_name, 1, content).await?;
    let prompt = added.ok_or_else(|| {
        ApiError::invalid("new_name", "There is a prompt with this name already.")
    })?;
    Ok((StatusCode::CREATED, Json(prompt)))
}

async fn newest(context: &Context, team: TeamId, name: &str) -> Result<Prompt, ApiError> {
    let mut connection = context.postgres.acquire().await?;
    let newest = select(&mut connection, team, name, Pick::Newest).await?;
    newest.ok_or(ApiError::NotFound)
}

/// Applies changes to the text, one after the other.
fn edited(prompt: Value, edits: &[Edit]) -> Result<Value, ApiError> {
    let invalid = |text: String| ApiError::invalid("edits", text);
    let Value::String(mut text) = prompt else {
        return Err(invalid(
            "Only a prompt that is a text can be edited.".into(),
        ));
    };
    if edits.is_empty() {
        return Err(invalid("Give at least one edit.".into()));
    }
    // Each one goes through the whole text.
    if edits.len() > MAX_EDITS {
        return Err(invalid(format!("At most {MAX_EDITS} edits at once.")));
    }
    for (n, Edit { old, new }) in edits.iter().enumerate() {
        let found = if old.is_empty() {
            0
        } else {
            text.matches(old.as_str()).count()
        };
        if found != 1 {
            let text = format!("`old` of edit {n} is there {found} times and must be there once.");
            return Err(invalid(text));
        }
        text = text.replacen(old.as_str(), new, 1);
        if text.len() > MAX_BYTES {
            return Err(invalid("The prompt is over 1 MB.".into()));
        }
    }
    Ok(text.into())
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
    let last = newest(&context, access.team.id, &name).await?;
    let conflict = || ApiError::Conflict("Somebody else has published a newer version.".into());
    if last.version != new.base_version {
        return Err(conflict());
    }
    let prompt = match (new.prompt, new.edits) {
        (Some(_), Some(_)) => {
            return Err(ApiError::invalid(
                "prompt",
                "Give `prompt` or `edits`, not both.",
            ));
        }
        (Some(prompt), None) => prompt,
        (None, Some(edits)) => edited(last.prompt, &edits)?,
        (None, None) if new.config.is_some() => last.prompt,
        (None, None) => {
            return Err(ApiError::invalid(
                "prompt",
                "Give `prompt`, `edits` or `config`.",
            ));
        }
    };
    check(&prompt)?;
    let content = Content {
        prompt,
        config: match new.config {
            Some(config) => check_config(Some(config))?,
            None => last.config,
        },
        description: new.version_description,
    };
    let added = insert(&context, &access, &name, last.version + 1, content).await?;
    added.map(Json).ok_or_else(conflict)
}

/// Takes a prompt away with all its versions. Programs that fetch it get 404.
#[utoipa::path(post, path = "/api/projects/{team_id}/llm_prompts/name/{name}/archive/",
    operation_id = "archiveAiPrompt",
    params(("team_id" = i64, Path), ("name" = String, Path)),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody)))]
async fn archive(
    State(context): State<Context>,
    Path((team, name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let access = access(&context, &headers, &team, None, true).await?;
    let team = access.team.id;
    let mut transaction = context.postgres.begin().await?;
    references::lock(&mut transaction, team).await?;
    let parents = references::referenced_by(&mut transaction, team, &name).await?;
    if !parents.is_empty() {
        let parents = references::names(&parents);
        let text = format!(
            "{} contains this prompt. Change that first.",
            parents.join(", ")
        );
        let parents = parents.into();
        return Ok(refused(
            StatusCode::CONFLICT,
            &text,
            "referencing_prompts",
            &parents,
        ));
    }
    let done = sqlx::query(
        "WITH labels AS (DELETE FROM ai_prompt_labels WHERE team_id = $1 AND prompt_name = $2) \
         UPDATE ai_prompts SET archived_at = now() \
         WHERE team_id = $1 AND name = $2 AND archived_at IS NULL",
    )
    .bind(team)
    .bind(&name)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    match done.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

/// Prompts that were archived, the last first. A name that was archived several times is there
/// once, with its last text.
#[utoipa::path(get, path = "/api/projects/{team_id}/llm_prompts/archived/",
    operation_id = "listArchivedAiPrompts", params(("team_id" = i64, Path)),
    responses((status = 200, body = Vec<ArchivedPrompt>), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn archived(
    State(context): State<Context>,
    Path(team): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Vec<ArchivedPrompt>>, ApiError> {
    let access = access(&context, &headers, &team, None, false).await?;
    let rows = sqlx::query_as(
        "SELECT one.name, left(p.prompt #>> '{}', 160) AS prompt_preview, one.version, \
             (SELECT count(*)::int FROM ai_prompts all_of WHERE all_of.team_id = $1 \
                 AND all_of.name = one.name AND all_of.archived_at = one.archived_at) AS version_count, \
             CASE WHEN u.id IS NOT NULL THEN jsonb_build_object( \
                 'id', u.id, 'first_name', u.name, 'email', u.email) END AS created_by, \
             one.created_at, one.archived_at, \
             NOT EXISTS (SELECT FROM ai_prompts live WHERE live.team_id = $1 \
                 AND live.name = one.name AND live.archived_at IS NULL) AS can_restore \
         FROM (SELECT DISTINCT ON (name) id, name, version, created_by, created_at, archived_at \
             FROM ai_prompts WHERE team_id = $1 AND archived_at IS NOT NULL \
             ORDER BY name, archived_at DESC, version DESC) one \
         JOIN ai_prompts p ON p.id = one.id LEFT JOIN users u ON u.id = one.created_by \
         ORDER BY one.archived_at DESC, one.name LIMIT 1000",
    )
    .bind(access.team.id)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(rows))
}

/// Brings back what was archived last under this name, with all its versions. Its labels are
/// gone: programs must not get another text because somebody has restored something. Refused if
/// the newest version contains prompts that do not exist any more.
#[utoipa::path(post, path = "/api/projects/{team_id}/llm_prompts/name/{name}/restore/",
    operation_id = "restoreAiPrompt",
    params(("team_id" = i64, Path), ("name" = String, Path)),
    responses((status = 200, body = Prompt), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody)))]
async fn restore(
    State(context): State<Context>,
    Path((team, name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<Prompt>, ApiError> {
    let access = access(&context, &headers, &team, None, true).await?;
    let team = access.team.id;
    let mut transaction = context.postgres.begin().await?;
    references::lock(&mut transaction, team).await?;
    if select(&mut transaction, team, &name, Pick::Newest)
        .await?
        .is_some()
    {
        let text = "There is a prompt with this name again. Archive that first.";
        return Err(ApiError::Conflict(text.into()));
    }
    let done = sqlx::query(
        "UPDATE ai_prompts SET archived_at = NULL WHERE team_id = $1 AND name = $2 \
         AND archived_at = (SELECT max(archived_at) FROM ai_prompts \
             WHERE team_id = $1 AND name = $2)",
    )
    .bind(team)
    .bind(&name)
    .execute(&mut *transaction)
    .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let prompt = select(&mut transaction, team, &name, Pick::Newest).await?;
    let prompt = prompt.ok_or(ApiError::NotFound)?;
    // What it contains can have been archived or changed meanwhile. Without this, programs would
    // get an error for a prompt that looks fine.
    references::check(&mut transaction, team, &name, &prompt.prompt).await?;
    transaction.commit().await?;
    Ok(Json(prompt))
}
