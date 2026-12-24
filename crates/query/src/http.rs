//! Endpoints for queries and for the SQL editor.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use app_core::query::{Freshness, QueryRequest, Waits};
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse as _, Response};
use axum::routing::post;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use futures::{StreamExt as _, stream};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{Semaphore, SemaphorePermit};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::editor::{
    self, AutocompleteRequest, SchemaTable, Suggestion, ValidateRequest, Validation,
};
use crate::engine::{self, QueryError};
use crate::extra;
use crate::queue::TICKET;
use crate::system;
use crate::work::aside;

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
    /// What only some kinds have, such as `resolved_date_range`.
    #[serde(flatten)]
    more: serde_json::Map<String, Value>,
}

/// Room for answers that clients have not taken yet, in KB.
static SENDING: Semaphore = Semaphore::const_new(20_000);
/// Smaller ones do not count.
const LARGE: usize = 100_000;
const SEND_TIME: Duration = Duration::from_secs(60);

/// Writes the answer. Slow clients cannot fill the memory with large ones.
fn send(answer: &QueryBodyResponse) -> Result<Response, ApiError> {
    let json = serde_json::to_vec(answer).map_err(ApiError::internal)?;
    let json_type = [(header::CONTENT_TYPE, "application/json")];
    if json.len() < LARGE {
        return Ok((json_type, json).into_response());
    }
    let json = json.into_boxed_slice();
    let room = u32::try_from(json.len() / 1000).unwrap_or(u32::MAX);
    let room = SENDING.try_acquire_many(room).map_err(|_| {
        let message = "Too many large results are being sent. Try again in a moment.";
        ApiError::Unavailable(message.into())
    })?;
    // What is not sent yet. A client that stops reading does not wake the stream, so a
    // timer takes it away.
    let rest = Arc::new(Mutex::new(Some((Bytes::from(json), room))));
    let late = Arc::downgrade(&rest);
    tokio::spawn(async move {
        tokio::time::sleep(SEND_TIME).await;
        if let Some(rest) = late.upgrade() {
            lock(&rest).take();
        }
    });
    let parts = stream::unfold(rest, |rest| async move {
        let part = match &mut *lock(&rest) {
            None => Err(std::io::Error::from(std::io::ErrorKind::TimedOut)),
            Some((bytes, _)) if bytes.is_empty() => return None,
            Some((bytes, _)) => Ok(bytes.split_to(bytes.len().min(64 << 10))),
        };
        Some((part, rest))
    });
    // The compression asks once more after the end, which `unfold` answers with a panic.
    let parts = parts.fuse();
    Ok((json_type, Body::from_stream(parts)).into_response())
}

type Rest = Option<(Bytes, SemaphorePermit<'static>)>;

fn lock(rest: &Mutex<Rest>) -> MutexGuard<'_, Rest> {
    rest.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Without `LowCardinality`, which is only about storage. PostHog does not show it.
fn plain_type(kind: &str) -> String {
    const STORED: &str = "LowCardinality(";
    let mut kind = kind.to_owned();
    while let Some(start) = kind.find(STORED) {
        let inner = start + STORED.len();
        let mut depth = 1;
        let end = kind[inner..].find(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth == 0
        });
        let Some(end) = end else { break };
        kind.remove(inner + end);
        kind.replace_range(start..inner, "");
    }
    kind
}

/// Runs a query.
#[utoipa::path(post, path = "/api/environments/{team_id}/query/", operation_id = "runQuery",
    params(("team_id" = i64, Path),
        ("X-Query-Id" = Option<String>, Header, description = "A name for this request, to ask what it waits for")),
    request_body = QueryBody,
    responses((status = 200, body = QueryBodyResponse), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 503, body = ErrorBody)))]
async fn run(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    Json(body): Json<QueryBody>,
) -> Result<Response, ApiError> {
    let access = context.auth.team(&headers, team, READ).await?;
    let kind = body.query.get("kind").and_then(Value::as_str);
    if let Some(node) = kind.and_then(extra::find) {
        let answer = node.run(&context, &headers, &access, &body.query).await?;
        return Ok(Json(answer).into_response());
    }
    let again = match &body.refresh {
        Some(Value::Bool(again)) => *again,
        Some(Value::String(mode)) => mode.contains("force"),
        _ => false,
    };
    let mut query = body.query;
    system::fill(&context, &headers, &access, &mut query).await?;
    let request = QueryRequest {
        query,
        filters_override: body.filters_override,
        variables_override: body.variables_override,
        freshness: match again {
            true => Freshness::Recalculate,
            false => Freshness::CacheAllowed,
        },
    };
    let name = headers.get(NAME).and_then(|name| name.to_str().ok());
    let name = name.filter(|name| name.len() <= 100).unwrap_or_default();
    let work = context
        .query
        .run_for(access.team.id, access.user_id, request);
    let response = TICKET.scope(name.to_owned(), work).await?;
    let columns = response.columns.clone().unwrap_or_default();
    let types = response
        .types
        .map(|types| {
            types
                .iter()
                .map(|kind| plain_type(kind))
                .collect::<Vec<_>>()
        })
        .map(|types| columns.into_iter().zip(types).collect());
    send(&QueryBodyResponse {
        results: response.results,
        columns: response.columns,
        types,
        has_more: response.has_more,
        is_cached: response.is_cached,
        last_refresh: response.calculated_at,
        timezone: access.team.timezone.clone(),
        more: response.more,
    })
}

/// The header with the name of a request.
const NAME: &str = "x-query-id";

#[derive(Debug, Deserialize)]
struct Named {
    name: String,
}

#[derive(Debug, Serialize, ToSchema)]
struct Turn {
    /// `null` if the query runs, or if there is none.
    waits: Option<Waits>,
}

/// Tells what a query of the same person waits for, by the `X-Query-Id` of its request.
#[utoipa::path(get, path = "/api/environments/{team_id}/query/turn/",
    operation_id = "getQueryTurn", params(("team_id" = i64, Path), ("name" = String, Query)),
    responses((status = 200, body = Turn), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn turn(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    Query(Named { name }): Query<Named>,
    headers: HeaderMap,
) -> Result<Json<Turn>, ApiError> {
    let access = context.auth.team(&headers, team, READ).await?;
    let waits = context.query.waits(access.team.id, access.user_id, &name);
    Ok(Json(Turn { waits }))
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
    let node = editor::node_of(&body, &target, &context.postgres).await?;
    let validation = aside(move || Ok::<_, QueryError>(editor::validate(&body, &node, &target)));
    Ok(Json(validation.await.map_err(QueryError::for_reader)?))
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
    let suggestions = editor::autocomplete(&context.postgres, body, &target).await?;
    Ok(Json(Suggestions { suggestions }))
}

#[derive(Debug, Serialize, ToSchema)]
struct Schema {
    tables: Vec<SchemaTable>,
    /// The last day for which `convertCurrency` has rates. Later days have the same.
    exchange_rates_until: chrono::NaiveDate,
}

/// The tables and columns that a HogQL text can use.
#[utoipa::path(get, path = "/api/environments/{team_id}/query/schema/",
    operation_id = "getQuerySchema", params(("team_id" = i64, Path)),
    responses((status = 200, body = Schema), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn schema(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
) -> Result<Json<Schema>, ApiError> {
    let access = context.auth.team(&headers, team, READ).await?;
    let group_types = context.persons.group_types(access.team.project_id).await?;
    let tables = editor::schema(&group_types);
    Ok(Json(Schema {
        tables,
        exchange_rates_until: app_core::schema::exchange_rates_until(),
    }))
}

pub(crate) fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new()
        .routes(routes!(run))
        .routes(routes!(turn))
        .routes(routes!(validate))
        .routes(routes!(autocomplete))
        .routes(routes!(schema))
        // PostHog's other name for it, which most clients use.
        .route("/api/projects/{team_id}/query/", post(run))
        .route("/api/projects/{team_id}/query", post(run))
        .layer(axum::middleware::from_fn(app_core::http::weigh_json))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_large_answer_can_be_asked_for_more_after_its_end() {
        let answer = QueryBodyResponse {
            results: Value::String("x".repeat(3 * LARGE)),
            columns: None,
            types: None,
            has_more: false,
            is_cached: false,
            last_refresh: Utc::now(),
            timezone: "UTC".into(),
            more: serde_json::Map::new(),
        };
        let mut parts = send(&answer).unwrap().into_body().into_data_stream();
        let mut length = 0;
        while let Some(part) = parts.next().await {
            length += part.unwrap().len();
        }
        assert!(length > 3 * LARGE);
        assert!(parts.next().await.is_none());
    }

    #[test]
    fn types_do_not_show_how_they_are_stored() {
        for (stored, plain) in [
            ("LowCardinality(String)", "String"),
            (
                "Array(LowCardinality(Nullable(String)))",
                "Array(Nullable(String))",
            ),
            ("Tuple(LowCardinality(String), Int8)", "Tuple(String, Int8)"),
            ("DateTime64(6, 'UTC')", "DateTime64(6, 'UTC')"),
        ] {
            assert_eq!(plain_type(stored), plain);
        }
    }
}
