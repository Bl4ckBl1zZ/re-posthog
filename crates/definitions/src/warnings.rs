//! What ingestion could not use, or had to change. `ingest` counts it for each day.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::{Params, QueryOf};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};

const READ: Scope = Scope::read("event_definition");
const MAX_DAYS: i32 = 90;

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Range {
    /// How many days, today included. At most 90; 30 if not given.
    days: Option<i32>,
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct IngestionWarning {
    #[serde(rename = "type")]
    #[sqlx(rename = "type")]
    pub kind: String,
    /// In all of the days.
    pub count: i64,
    pub last_seen_at: DateTime<Utc>,
    /// One number for each day in UTC, the oldest first.
    pub per_day: Vec<i64>,
    /// About the last event, such as its `uuid`.
    #[schema(value_type = Object)]
    pub sample: Value,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IngestionWarnings {
    pub results: Vec<IngestionWarning>,
}

/// The kinds of warnings of the last days, the latest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/ingestion_warnings",
    operation_id = "listIngestionWarnings", tag = "ingestion_warnings",
    params(("team_id" = i64, Path), Range),
    responses((status = 200, body = IngestionWarnings), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(range): QueryOf<Range>,
    headers: HeaderMap,
) -> Result<Json<IngestionWarnings>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    let days = range.days.unwrap_or(30);
    if !(1..=MAX_DAYS).contains(&days) {
        return Err(ApiError::invalid("days", "Give a number from 1 to 90."));
    }
    let results = sqlx::query_as(
        "WITH days AS (SELECT (now() AT TIME ZONE 'UTC')::date - n AS day
                       FROM generate_series(0, $2 - 1) n),
              found AS (SELECT * FROM ingestion_warnings
                        WHERE team_id = $1 AND day >= (SELECT min(day) FROM days))
         SELECT f.type, sum(f.count)::bigint AS count, max(f.last_seen_at) AS last_seen_at,
             (SELECT array_agg(coalesce(o.count, 0) ORDER BY d.day)
              FROM days d LEFT JOIN found o ON o.day = d.day AND o.type = f.type) AS per_day,
             (array_agg(f.sample - 'batch' ORDER BY f.day DESC))[1] AS sample
         FROM found f GROUP BY f.type ORDER BY max(f.last_seen_at) DESC, f.type",
    )
    .bind(access.team.id)
    .bind(days)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(IngestionWarnings { results }))
}
