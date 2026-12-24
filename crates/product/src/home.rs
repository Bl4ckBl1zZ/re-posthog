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
    let places: Option<(Option<i64>, bool, Option<i64>)> = sqlx::query_as(
        "SELECT project.id, own.user_id IS NOT NULL AND own.dashboard_id IS NULL, mine.id
         FROM teams t
         LEFT JOIN dashboards project ON project.team_id = t.id
            AND project.id::text = t.settings ->> 'primary_dashboard_id'
            AND project.deleted_at IS NULL
         LEFT JOIN home_dashboards own ON own.team_id = t.id AND own.user_id = $2
         LEFT JOIN dashboards mine ON mine.id = own.dashboard_id AND mine.team_id = t.id
            AND mine.deleted_at IS NULL
         WHERE t.id = $1",
    )
    .bind(access.owner)
    .bind(access.user)
    .fetch_optional(&context.postgres)
    .await?;
    let (project, wants_none, mine) = places.unwrap_or_default();
    // One that was deleted does not count, so the dashboard of the project is back.
    let primary = if wants_none { None } else { mine.or(project) };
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
        "own_dashboard": mine,
        "project_dashboard": project,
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

/// A dashboard of the project, or null for none.
async fn chosen(
    context: &Context,
    access: &Access,
    body: &Body,
    key: &str,
) -> Result<Option<Option<i64>>, ApiError> {
    let Some(value) = body.0.get(key) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(Some(None));
    }
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM dashboards
            WHERE team_id = $1 AND id = $2 AND deleted_at IS NULL)",
    )
    .bind(access.owner)
    .bind(value.as_i64())
    .fetch_one(&context.postgres)
    .await?;
    match exists {
        true => Ok(Some(value.as_i64())),
        false => Err(ApiError::invalid(key, "Dashboard not found.")),
    }
}

/// Chooses the dashboard on the home page of the caller: `primary_dashboard`, null for none.
/// `project_dashboard` is the one of all who have not chosen one, and `use_project` goes back
/// to it.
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
    let mut project = chosen(&context, &access, &body, "project_dashboard").await?;
    let own = chosen(&context, &access, &body, "primary_dashboard").await?;
    let use_project = body.flag("use_project")? == Some(true);
    let mut transaction = context.postgres.begin().await?;
    match (access.user, own) {
        (Some(user), _) if use_project => {
            sqlx::query("DELETE FROM home_dashboards WHERE user_id = $1 AND team_id = $2")
                .bind(user)
                .bind(access.owner)
                .execute(&mut *transaction)
                .await?;
        }
        (Some(user), Some(dashboard)) => {
            sqlx::query(
                "INSERT INTO home_dashboards (user_id, team_id, dashboard_id)
                 VALUES ($1, $2, $3)
                 ON CONFLICT (user_id, team_id) DO UPDATE SET dashboard_id = excluded.dashboard_id",
            )
            .bind(user)
            .bind(access.owner)
            .bind(dashboard)
            .execute(&mut *transaction)
            .await?;
        }
        // A key of the project has no home page of its own.
        (None, Some(dashboard)) if project.is_none() => project = Some(dashboard),
        _ => {}
    }
    if let Some(dashboard) = project {
        sqlx::query(
            "UPDATE teams SET settings = settings || jsonb_build_object('primary_dashboard_id', $2::bigint)
             WHERE id = $1",
        )
        .bind(access.owner)
        .bind(dashboard)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(Json(home(&context, &access).await?))
}
