//! Versions of an app, which `posthog-cli` registers with source maps.

use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{Body, READ, WRITE, check_text, page, read_body};

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct Release {
    id: Uuid,
    hash_id: String,
    created_at: DateTime<Utc>,
    #[schema(value_type = Option<Object>)]
    metadata: Option<Value>,
    version: String,
    project: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReleaseList {
    count: i64,
    results: Vec<Release>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewRelease {
    version: String,
    project: String,
    /// Made up if missing.
    hash_id: Option<String>,
    #[schema(value_type = Option<Object>)]
    metadata: Option<Map<String, Value>>,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct Filters {
    project: Option<String>,
    version: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

/// Lists releases, the newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/error_tracking/releases",
    operation_id = "listErrorReleases", tag = "error_tracking",
    params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = ReleaseList), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    Query(filters): Query<Filters>,
    headers: HeaderMap,
) -> Result<Json<ReleaseList>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    let (limit, offset) = page(filters.limit, filters.offset);
    const WHERE: &str = "FROM error_releases WHERE team_id = $1 \
        AND ($2::text IS NULL OR project = $2) AND ($3::text IS NULL OR version = $3)";
    let count = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) {WHERE}")))
        .bind(team)
        .bind(&filters.project)
        .bind(&filters.version)
        .fetch_one(&context.postgres)
        .await?;
    let sql = format!("SELECT * {WHERE} ORDER BY created_at DESC, id LIMIT $4 OFFSET $5");
    let results = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(team)
        .bind(&filters.project)
        .bind(&filters.version)
        .bind(limit)
        .bind(offset)
        .fetch_all(&context.postgres)
        .await?;
    Ok(Json(ReleaseList { count, results }))
}

/// Registers a release.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/releases",
    operation_id = "createErrorRelease", tag = "error_tracking",
    params(("team_id" = i64, Path)), request_body = NewRelease,
    responses((status = 201, body = Release), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn create(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Body<NewRelease>,
) -> Result<(StatusCode, Json<Release>), ApiError> {
    let team = context.auth.team(&headers, team, WRITE).await?.team.id;
    let new = read_body(body)?;
    let hash_id = new.hash_id.filter(|hash| !hash.is_empty());
    let hash_id = hash_id.unwrap_or_else(|| Uuid::now_v7().to_string());
    for (attr, text, most) in [
        ("version", &new.version, 1000),
        ("project", &new.project, 1000),
        ("hash_id", &hash_id, 128),
    ] {
        check_text(attr, text, most)?;
        if text.is_empty() {
            return Err(ApiError::invalid(attr, "This is needed."));
        }
    }
    let metadata = new.metadata.map(Value::from);
    if metadata
        .as_ref()
        .is_some_and(|m| m.to_string().contains("\\u0000"))
    {
        return Err(ApiError::invalid("metadata", "NUL is not allowed."));
    }
    let release = sqlx::query_as(
        "INSERT INTO error_releases (team_id, hash_id, version, project, metadata) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING RETURNING *",
    )
    .bind(team)
    .bind(hash_id)
    .bind(new.version)
    .bind(new.project)
    .bind(metadata)
    .fetch_optional(&context.postgres)
    .await?;
    let release = release.ok_or_else(|| ApiError::Invalid {
        code: "release_hash_in_use",
        detail: "This hash id is already in use.".into(),
        attr: Some("hash_id".into()),
    })?;
    Ok((StatusCode::CREATED, Json(release)))
}

/// Finds a release by its hash.
#[utoipa::path(get, path = "/api/projects/{team_id}/error_tracking/releases/hash/{hash_id}",
    operation_id = "getErrorReleaseByHash", tag = "error_tracking",
    params(("team_id" = i64, Path), ("hash_id" = String, Path)),
    responses((status = 200, body = Release), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn by_hash(
    State(context): State<Context>,
    Path((team, hash)): Path<(TeamId, String)>,
    headers: HeaderMap,
) -> Result<Json<Release>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    if hash.contains('\0') {
        return Err(ApiError::NotFound);
    }
    let release = sqlx::query_as(
        "SELECT id, hash_id, created_at, metadata, version, project FROM error_releases WHERE team_id = $1 AND hash_id = $2",
    );
    let release = release.bind(team).bind(hash);
    Ok(Json(release.fetch_one(&context.postgres).await?))
}
