//! What uses an event: insights, experiments, actions, cohorts and destinations.

use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::Params;
use app_core::ids::TeamId;
use app_core::user_json;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::events::READ;

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct EventReference {
    /// `insight`, `experiment`, `action`, `cohort` or `destination`.
    #[serde(rename = "type")]
    #[sqlx(rename = "type")]
    kind: String,
    id: String,
    name: String,
    /// Of an insight, for its address.
    short_id: Option<String>,
    /// The environment it belongs to. Null if all of the project have it.
    team_id: Option<i64>,
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct EventReferences {
    /// At most 500, the newest first.
    results: Vec<EventReference>,
}

/// Whether the JSON names the event, as a series of an insight or a filter of anything else has
/// it. Strict, since otherwise the parts of a list would count as one.
macro_rules! names_it {
    ($column:literal) => {
        concat!(
            "jsonb_path_exists(",
            $column,
            ", 'strict $.** ? ((@.kind == \"EventsNode\" && @.event == $name) \
                || (@.type == \"events\" && @.id == $name) \
                || (@.event_type == \"events\" && @.key == $name) \
                || (@.seq_event_type == \"events\" && @.seq_event == $name))', ",
            "jsonb_build_object('name', $2::text), true)"
        )
    };
}

/// Where the event is used, also in the text of SQL insights.
#[utoipa::path(get, path = "/api/projects/{team_id}/event_definitions/{id}/references",
    operation_id = "getEventReferences", tag = "definitions",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = EventReferences), (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<EventReferences>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    let project = access.team.project_id;
    let name: String =
        sqlx::query_scalar("SELECT name FROM event_definitions WHERE project_id = $1 AND id = $2")
            .bind(project)
            .bind(id)
            .fetch_one(&context.postgres)
            .await?;
    let results = sqlx::query_as(concat!(
        "SELECT * FROM (
         SELECT 'insight' AS type, i.id::text AS id, i.name, i.short_id, i.team_id, ",
        user_json!("i.created_by"),
        " AS created_by, i.created_at
         FROM insights i JOIN teams t ON t.id = i.team_id
         WHERE t.project_id = $1 AND i.deleted_at IS NULL AND (",
        names_it!("i.query"),
        " OR strpos(coalesce(i.query #>> '{source,query}', i.query ->> 'query', ''),
                 '''' || $2 || '''') > 0)
         UNION ALL
         SELECT 'experiment', e.id::text, e.name, NULL, e.team_id, ",
        user_json!("e.created_by"),
        ", e.created_at
         FROM experiments e JOIN teams t ON t.id = e.team_id
         WHERE t.project_id = $1 AND e.deleted_at IS NULL AND (",
        names_it!("e.metrics"),
        " OR ",
        names_it!("e.metrics_secondary"),
        " OR ",
        names_it!("e.exposure_criteria"),
        ")
         UNION ALL
         SELECT 'destination', d.id::text, d.name, NULL, d.team_id, ",
        user_json!("d.created_by"),
        ", d.created_at
         FROM destinations d JOIN teams t ON t.id = d.team_id
         WHERE t.project_id = $1 AND d.deleted_at IS NULL
             AND jsonb_path_exists(d.filters, 'strict $.events[*] ? (@.id == $name)',
                 jsonb_build_object('name', $2::text), true)
         UNION ALL
         SELECT 'action', a.id::text, a.name, NULL, NULL, ",
        user_json!("a.created_by"),
        ", a.created_at
         FROM actions a WHERE a.project_id = $1 AND a.deleted_at IS NULL
             AND jsonb_path_exists(a.steps, 'strict $[*] ? (@.event == $name)',
                 jsonb_build_object('name', $2::text), true)
         UNION ALL
         SELECT 'cohort', c.id::text, c.name, NULL, NULL, ",
        user_json!("c.created_by"),
        ", c.created_at
         FROM cohorts c WHERE c.project_id = $1 AND c.deleted_at IS NULL AND NOT c.is_static AND ",
        names_it!("c.filters"),
        ") AS found ORDER BY created_at DESC, type, id LIMIT 500"
    ))
    .bind(project)
    .bind(name)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(EventReferences { results }))
}
