//! For instance admins: what is being deleted, and a way back.

use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::Params;
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::request::{self, Deletion};

const TAG: &str = "instance";

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[schema(as = DataDeletions)]
pub(crate) struct Deletions {
    results: Vec<Deletion>,
}

/// The last 500 deletions of projects, environments and organisations, newest first.
#[utoipa::path(get, path = "/api/instance/deletions", operation_id = "listDataDeletions",
    tag = TAG, responses((status = 200, body = Deletions), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody)))]
pub(crate) async fn list(
    State(context): State<Context>,
    headers: HeaderMap,
) -> Result<Json<Deletions>, ApiError> {
    context.auth.instance_admin(&headers, false).await?;
    let results = sqlx::query_as("SELECT * FROM data_deletions ORDER BY id DESC LIMIT 500")
        .fetch_all(&context.postgres)
        .await?;
    Ok(Json(Deletions { results }))
}

/// Brings back what was deleted, if its data is still there.
#[utoipa::path(post, path = "/api/instance/deletions/{id}/cancel",
    operation_id = "cancelDataDeletion", tag = TAG, params(("id" = i64, Path)),
    responses((status = 200, body = Deletion), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 409, description = "It has started", body = ErrorBody)))]
pub(crate) async fn cancel(
    State(context): State<Context>,
    Params(id): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Deletion>, ApiError> {
    context.auth.instance_admin(&headers, true).await?;
    let mut transaction = context.postgres.begin().await?;
    let cancelled = request::cancel(&mut transaction, id).await?;
    transaction.commit().await?;
    let teams: Vec<TeamId> = cancelled.team_ids.iter().copied().map(TeamId).collect();
    context.teams.forget(&teams).await;
    Ok(Json(cancelled))
}
