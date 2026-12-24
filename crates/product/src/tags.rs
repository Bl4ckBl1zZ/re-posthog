//! All tags of a project, for the boxes in which people choose some.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::http::{Params, access, add};

const MOST: i64 = 5000;

pub fn routes() -> OpenApiRouter<Context> {
    add(OpenApiRouter::new(), routes!(list))
}

/// Every tag that something in the project has, by name. What is deleted does not count.
#[utoipa::path(get, path = "/api/projects/{team_id}/tags/", operation_id = "listTags",
    tag = "tags", params(("team_id" = i64, Path)),
    responses((status = 200, body = Vec<String>), (status = 401, body = ErrorBody)))]
async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Vec<String>>, ApiError> {
    let access = access(&context, &headers, team, Scope::read("project")).await?;
    // $1: what belongs to all environments. $2: this one. $3: the project.
    let tags = sqlx::query_scalar(
        "SELECT tag FROM (
             SELECT unnest(tags) FROM insights WHERE team_id = $1 AND deleted_at IS NULL
             UNION SELECT unnest(tags) FROM dashboards WHERE team_id = $1 AND deleted_at IS NULL
             UNION SELECT unnest(tags) FROM dashboard_templates WHERE team_id = $1
             UNION SELECT unnest(tags) FROM feature_flags
                 WHERE team_id = $2 AND deleted_at IS NULL
             UNION SELECT unnest(tags) FROM experiments WHERE team_id = $2 AND deleted_at IS NULL
             UNION SELECT unnest(tags) FROM experiment_saved_metrics WHERE team_id = $2
             UNION SELECT name FROM error_issue_tags WHERE team_id = $2 AND NOT is_removed
             UNION SELECT unnest(tags) FROM actions WHERE project_id = $3 AND deleted_at IS NULL
             UNION SELECT unnest(tags) FROM event_definitions WHERE project_id = $3
             UNION SELECT unnest(tags) FROM property_definitions WHERE project_id = $3
         ) used (tag)
         WHERE tag <> '' ORDER BY lower(tag), tag LIMIT $4",
    )
    .bind(access.owner)
    .bind(access.team.id)
    .bind(access.team.project_id)
    .bind(MOST)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(tags))
}
