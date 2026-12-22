//! Lists, retries and cancels jobs. For instance admins only: jobs belong to the
//! installation, not to a project.

use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::store::{self, JobState};

/// Requests look at this many jobs at most: finished ones are kept for a while, and
/// can be millions.
const SCAN: i64 = 50_000;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new()
        .routes(routes!(list))
        .routes(routes!(counts))
        .routes(routes!(retry))
        .routes(routes!(cancel))
}

/// The payload is left out, since it can contain customer data.
#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
struct Job {
    id: i64,
    kind: String,
    unique_key: Option<String>,
    state: JobState,
    /// When it can start, or could.
    run_at: DateTime<Utc>,
    attempt: i32,
    max_attempts: i32,
    /// Of the last attempt that failed, also if a later one worked. Written by the
    /// job, which must not put customer data in it.
    last_error: Option<String>,
    created_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct JobPage {
    results: Vec<Job>,
    /// Pass as `before` for the next page. Null on the last one. With filters a page
    /// can be short or empty and still have a next one.
    next: Option<i64>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Filters {
    state: Option<JobState>,
    kind: Option<String>,
    /// Only jobs with a lower id.
    before: Option<i64>,
    /// 1 to 500; 100 if not given.
    limit: Option<i64>,
}

/// Newest first.
#[utoipa::path(get, path = "/api/instance/jobs", operation_id = "listJobs", params(Filters),
    responses((status = 200, body = JobPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody)))]
async fn list(
    State(context): State<Context>,
    headers: HeaderMap,
    filters: Result<Query<Filters>, QueryRejection>,
) -> Result<Json<JobPage>, ApiError> {
    context.auth.instance_admin(&headers, false).await?;
    let Query(filters) = filters.map_err(|error| ApiError::Invalid {
        code: "invalid_input",
        detail: error.body_text(),
        attr: None,
    })?;
    let limit = filters.limit.unwrap_or(100);
    if !(1..=500).contains(&limit) {
        return Err(ApiError::invalid("limit", "Must be between 1 and 500."));
    }
    // Postgres text has no NUL.
    if filters
        .kind
        .as_ref()
        .is_some_and(|kind| kind.contains('\0'))
    {
        return Err(ApiError::invalid("kind", "Must not contain NUL."));
    }
    // The last job of the part we look at, if there are more.
    let end: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM jobs WHERE $1::bigint IS NULL OR id < $1
         ORDER BY id DESC OFFSET $2 LIMIT 1",
    )
    .bind(filters.before)
    .bind(SCAN - 1)
    .fetch_optional(&context.postgres)
    .await?;
    let mut results: Vec<Job> = sqlx::query_as(
        "SELECT id, kind, unique_key, state, run_at, attempt, max_attempts, last_error,
             created_at, finished_at
         FROM jobs
         WHERE ($1::text IS NULL OR state = $1) AND ($2::text IS NULL OR kind = $2)
             AND ($3::bigint IS NULL OR id < $3) AND ($4::bigint IS NULL OR id >= $4)
         ORDER BY id DESC LIMIT $5",
    )
    .bind(filters.state)
    .bind(filters.kind)
    .bind(filters.before)
    .bind(end)
    .bind(limit + 1)
    .fetch_all(&context.postgres)
    .await?;
    let more = results.len() as i64 > limit;
    results.truncate(limit as usize);
    let next = if more {
        results.last().map(|job| job.id)
    } else {
        end
    };
    Ok(Json(JobPage { results, next }))
}

#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
struct JobCount {
    kind: String,
    state: JobState,
    jobs: i64,
    /// For waiting jobs: how long the first one has been due.
    late_seconds: Option<f64>,
}

/// Jobs per kind and state, to see what waits and what fails. Of the finished ones,
/// only the last 50,000 are counted.
#[utoipa::path(get, path = "/api/instance/jobs/counts", operation_id = "countJobs",
    responses((status = 200, body = Vec<JobCount>), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody)))]
async fn counts(
    State(context): State<Context>,
    headers: HeaderMap,
) -> Result<Json<Vec<JobCount>>, ApiError> {
    context.auth.instance_admin(&headers, false).await?;
    let counts = sqlx::query_as(
        "SELECT kind, state, count(*) AS jobs,
             CASE state WHEN 'ready' THEN
                 greatest(extract(epoch FROM now() - min(run_at)), 0)::float8 END AS late_seconds
         FROM (
             SELECT kind, state, run_at FROM jobs WHERE state = 'ready'
             UNION ALL
             SELECT kind, state, NULL FROM jobs WHERE state = 'running'
             UNION ALL
             (SELECT kind, state, NULL FROM jobs WHERE state IN ('done', 'failed')
              ORDER BY finished_at DESC LIMIT $1)) AS recent
         GROUP BY kind, state ORDER BY kind, state",
    )
    .bind(SCAN);
    Ok(Json(counts.fetch_all(&context.postgres).await?))
}

fn id(path: Result<Path<i64>, PathRejection>) -> Result<i64, ApiError> {
    path.map(|Path(id)| id).map_err(|_| ApiError::NotFound)
}

/// Runs a failed or cancelled job again, or a waiting one now.
#[utoipa::path(post, path = "/api/instance/jobs/{id}/retry", operation_id = "retryJob",
    params(("id" = i64, Path)),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, description = "It is running or done, or a newer one with its key waits",
            body = ErrorBody)))]
async fn retry(
    State(context): State<Context>,
    headers: HeaderMap,
    path: Result<Path<i64>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    context.auth.instance_admin(&headers, true).await?;
    store::retry(&context.postgres, id(path)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Fails a job that is not finished. A running one is told to stop, and stays in
/// the state `running` until it has.
#[utoipa::path(post, path = "/api/instance/jobs/{id}/cancel", operation_id = "cancelJob",
    params(("id" = i64, Path)),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, description = "It is already finished", body = ErrorBody)))]
async fn cancel(
    State(context): State<Context>,
    headers: HeaderMap,
    path: Result<Path<i64>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    context.auth.instance_admin(&headers, true).await?;
    store::cancel(&context.postgres, id(path)?).await?;
    Ok(StatusCode::NO_CONTENT)
}
