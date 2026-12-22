//! Endpoints for queries and for the SQL editor.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use app_core::query::{Freshness, QueryRequest};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::editor::{self, AutocompleteRequest, Suggestion, ValidateRequest, Validation};
use crate::engine;

const READ: Scope = Scope::read("query");

/// As in PostHog, with more names for the same than we need.
#[derive(Debug, Deserialize, ToSchema)]
struct QueryBody {
    /// A query node in PostHog's format, with its `kind`.
    query: Value,
    /// `true` or a word with `force` runs the query again. Everything else allows a
    /// recent result.
    #[serde(default)]
    refresh: Option<Value>,
    #[serde(default)]
    filters_override: Option<Value>,
    #[serde(default)]
    variables_override: Option<Value>,
}

#[derive(Debug, Serialize, ToSchema)]
struct QueryBodyResponse {
    /// Rows, for HogQL and events.
    results: Value,
    columns: Option<Vec<String>>,
    /// Name and ClickHouse type of each column.
    types: Option<Vec<(String, String)>>,
    #[serde(rename = "hasMore")]
    has_more: bool,
    is_cached: bool,
    last_refresh: DateTime<Utc>,
    timezone: String,
}

/// Runs a query.
#[utoipa::path(post, path = "/api/environments/{team_id}/query/", operation_id = "runQuery",
    params(("team_id" = i64, Path)), request_body = QueryBody,
    responses((status = 200, body = QueryBodyResponse), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 503, body = ErrorBody)))]
async fn run(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    Json(body): Json<QueryBody>,
) -> Result<Json<QueryBodyResponse>, ApiError> {
    let access = context.auth.team(&headers, team, READ).await?;
    let again = match &body.refresh {
        Some(Value::Bool(again)) => *again,
        Some(Value::String(mode)) => mode.contains("force"),
        _ => false,
    };
    let request = QueryRequest {
        query: body.query,
        filters_override: body.filters_override,
        variables_override: body.variables_override,
        freshness: match again {
            true => Freshness::Recalculate,
            false => Freshness::CacheAllowed,
        },
    };
    let response = context.query.run(access.team.id, request).await?;
    let columns = response.columns.clone().unwrap_or_default();
    let types = response
        .types
        .map(|types| columns.into_iter().zip(types).collect());
    Ok(Json(QueryBodyResponse {
        results: response.results,
        columns: response.columns,
        types,
        has_more: response.has_more,
        is_cached: response.is_cached,
        last_refresh: response.calculated_at,
        timezone: access.team.timezone.clone(),
    }))
}

/// Checks a HogQL text without running it.
#[utoipa::path(post, path = "/api/environments/{team_id}/query/validate/",
    operation_id = "validateQuery", params(("team_id" = i64, Path)),
    request_body = ValidateRequest,
    responses((status = 200, body = Validation), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn validate(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    Json(body): Json<ValidateRequest>,
) -> Result<Json<Validation>, ApiError> {
    let access = context.auth.team(&headers, team, READ).await?;
    let target = engine::target(&context, access.team).await?;
    Ok(Json(editor::validate(&body, &target)?))
}

#[derive(Debug, Serialize, ToSchema)]
struct Suggestions {
    suggestions: Vec<Suggestion>,
}

/// What can be written at a place in a HogQL text.
#[utoipa::path(post, path = "/api/environments/{team_id}/query/autocomplete/",
    operation_id = "autocompleteQuery", params(("team_id" = i64, Path)),
    request_body = AutocompleteRequest,
    responses((status = 200, body = Suggestions), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn autocomplete(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    Json(body): Json<AutocompleteRequest>,
) -> Result<Json<Suggestions>, ApiError> {
    let access = context.auth.team(&headers, team, READ).await?;
    let target = engine::target(&context, access.team).await?;
    let suggestions = editor::autocomplete(&context.postgres, &body, &target).await?;
    Ok(Json(Suggestions { suggestions }))
}

pub(crate) fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new()
        .routes(routes!(run))
        .routes(routes!(validate))
        .routes(routes!(autocomplete))
}
