//! The home page of a project: its main dashboard, and what the caller used last.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::http::{Access, Body, Params, access, add};
use crate::insights::{complete, insight_json, recent};

const READ: Scope = Scope::read("dashboard");
const WRITE: Scope = Scope::write("dashboard");

pub fn routes() -> OpenApiRouter<Context> {
    add(OpenApiRouter::new(), routes!(get, update))
}

async fn home(context: &Context, access: &Access) -> Result<Value, ApiError> {
    // The key is the column of PostHog's team.
    let primary: Option<i64> = sqlx::query_scalar(
        "SELECT d.id FROM teams t JOIN dashboards d ON d.team_id = t.id
            AND d.id::text = t.settings ->> 'primary_dashboard_id' AND d.deleted_at IS NULL
         WHERE t.id = $1",
    )
    .bind(access.owner)
    .fetch_optional(&context.postgres)
    .await?;
    let dashboards: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('id', id, 'name', name, 'pinned', pinned,
            'last_accessed_at', last_accessed_at)
         FROM dashboards WHERE team_id = $1 AND deleted_at IS NULL
         ORDER BY pinned DESC, last_accessed_at DESC NULLS LAST, id DESC LIMIT 8",
    )
    .bind(access.owner)
    .fetch_all(&context.postgres)
    .await?;
    const FAVORITES: &str = concat!(
        "SELECT ",
        insight_json!(),
        " FROM insights i WHERE i.team_id = $1 AND i.favorited AND i.deleted_at IS NULL ",
        "ORDER BY i.last_modified_at DESC, i.id DESC LIMIT 8"
    );
    let favorites: Vec<Value> = sqlx::query_scalar(FAVORITES)
        .bind(access.owner)
        .fetch_all(&context.postgres)
        .await?;
    Ok(json!({
        "primary_dashboard": primary,
        "dashboards": dashboards,
        "recent_insights": recent(&context.postgres, access, 8).await?,
        "favorite_insights": favorites.into_iter().map(complete).collect::<Vec<_>>(),
    }))
}

/// What the home page shows.
#[utoipa::path(get, path = "/api/projects/{team_id}/home/", operation_id = "getHome",
    tag = "home", params(("team_id" = i64, Path)),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn get(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    Ok(Json(home(&context, &access).await?))
}

/// Chooses the dashboard of the home page: `primary_dashboard`, or null for none.
#[utoipa::path(patch, path = "/api/projects/{team_id}/home/", operation_id = "updateHome",
    tag = "home", params(("team_id" = i64, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody)))]
async fn update(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    if let Some(chosen) = body.0.get("primary_dashboard") {
        let done = sqlx::query(
            "UPDATE teams SET settings = settings || jsonb_build_object('primary_dashboard_id', $2)
             WHERE id = $1 AND ($2::bigint IS NULL OR EXISTS (SELECT FROM dashboards
                WHERE team_id = $1 AND id = $2 AND deleted_at IS NULL))",
        )
        .bind(access.owner)
        .bind(chosen.as_i64())
        .execute(&context.postgres)
        .await?;
        if done.rows_affected() == 0 || (chosen.as_i64().is_none() && !chosen.is_null()) {
            return Err(ApiError::invalid(
                "primary_dashboard",
                "Dashboard not found.",
            ));
        }
    }
    Ok(Json(home(&context, &access).await?))
}
