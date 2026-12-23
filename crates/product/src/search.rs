//! One search over everything that people have made.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use utoipa::IntoParams;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::http::{Params, QueryOf, access, add, contains};

const LIMIT: usize = 25;

pub fn routes() -> OpenApiRouter<Context> {
    add(OpenApiRouter::new(), routes!(search))
}

/// A kind of object. To search in a new one, add it here.
struct Entity {
    /// PostHog's name.
    name: &'static str,
    scope: &'static str,
    /// `$1` is the environment that has the insights, `$2` the one that was asked, `$3`
    /// the project.
    rows: &'static str,
    id: &'static str,
    title: &'static str,
    more: &'static str,
    extra: &'static str,
}

const ENTITIES: [Entity; 13] = [
    Entity {
        name: "insight",
        scope: "insight",
        rows: "insights WHERE team_id = $1 AND deleted_at IS NULL AND saved AND $2 > 0 AND $3 > 0",
        id: "short_id",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description, 'query', query",
    },
    Entity {
        name: "dashboard",
        scope: "dashboard",
        rows: "dashboards WHERE team_id = $1 AND deleted_at IS NULL AND $2 > 0 AND $3 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description",
    },
    Entity {
        name: "feature_flag",
        scope: "feature_flag",
        rows: "feature_flags WHERE team_id = $2 AND deleted_at IS NULL AND archived_at IS NULL \
               AND $1 > 0 AND $3 > 0",
        id: "id::text",
        title: "key",
        more: "name",
        extra: "'key', key, 'name', name, 'active', active",
    },
    Entity {
        name: "cohort",
        scope: "cohort",
        rows: "cohorts WHERE project_id = $3 AND deleted_at IS NULL AND $1 > 0 AND $2 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description",
    },
    Entity {
        name: "action",
        scope: "action",
        rows: "actions WHERE project_id = $3 AND deleted_at IS NULL AND $1 > 0 AND $2 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description",
    },
    Entity {
        name: "event_definition",
        scope: "event_definition",
        rows: "event_definitions WHERE project_id = $3 AND NOT hidden AND $1 > 0 AND $2 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name",
    },
    Entity {
        name: "property_definition",
        scope: "property_definition",
        rows: "property_definitions WHERE project_id = $3 AND NOT hidden AND $1 > 0 AND $2 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'type', type",
    },
    Entity {
        name: "session_recording_playlist",
        scope: "session_recording_playlist",
        rows: "recording_playlists WHERE team_id = $2 AND deleted_at IS NULL AND $1 > 0 AND $3 > 0",
        id: "short_id",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description",
    },
    Entity {
        name: "experiment",
        scope: "experiment",
        rows: "experiments WHERE team_id = $2 AND deleted_at IS NULL AND $1 > 0 AND $3 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description",
    },
    Entity {
        name: "survey",
        scope: "survey",
        rows: "surveys WHERE team_id = $2 AND $1 > 0 AND $3 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description",
    },
    Entity {
        name: "early_access_feature",
        scope: "early_access_feature",
        rows: "early_access_features WHERE team_id = $2 AND $1 > 0 AND $3 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'stage', stage",
    },
    Entity {
        name: "error_tracking_issue",
        scope: "error_tracking",
        rows: "error_issues WHERE team_id = $2 AND $1 > 0 AND $3 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description, 'status', status",
    },
    Entity {
        name: "prompt",
        scope: "llm_prompt",
        // The newest version of each.
        rows: "(SELECT DISTINCT ON (name) name, coalesce(description, '') AS description \
               FROM ai_prompts WHERE team_id = $2 AND archived_at IS NULL \
               ORDER BY name, version DESC) prompts WHERE $1 > 0 AND $3 > 0",
        id: "name",
        title: "name",
        more: "description",
        extra: "'name', name",
    },
];

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct SearchQuery {
    /// Without it, what was made last.
    q: Option<String>,
    /// Names of the kinds to search in, with commas. All without it.
    entities: Option<String>,
}

/// Searches in names and descriptions. The best matches come first.
#[utoipa::path(get, path = "/api/projects/{team_id}/search/", operation_id = "search",
    tag = "search", params(("team_id" = i64, Path), SearchQuery),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn search(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<SearchQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let text = query.q.unwrap_or_default();
    let text = text.trim();
    if text.chars().count() > 200 {
        return Err(ApiError::invalid("q", "Too long."));
    }
    let wanted: Vec<_> = query
        .entities
        .iter()
        .flat_map(|list| list.split(','))
        .map(str::trim)
        .collect();
    let is_wanted = |entity: &&Entity| wanted.is_empty() || wanted.contains(&entity.name);
    let mut found: Vec<(f32, Value)> = Vec::new();
    let mut counts = Map::new();
    let mut refused = None;
    for entity in ENTITIES.iter().filter(is_wanted) {
        // A key may see only some of the kinds.
        let scope = Scope::read(entity.scope);
        let access = match context.auth.team(&headers, TeamId(team), scope).await {
            Ok(_) => access(&context, &headers, team, scope).await?,
            Err(ApiError::Forbidden) => {
                refused = Some(ApiError::Forbidden);
                continue;
            }
            Err(error) => return Err(error),
        };
        let Entity {
            name,
            rows,
            id,
            title,
            more,
            extra,
            ..
        } = entity;
        let sql = format!(
            "SELECT (CASE WHEN lower({title}) = lower($5) THEN 4 WHEN {id} = $5 THEN 4
                WHEN {title} ILIKE substr($4, 2) THEN 3 WHEN {title} ILIKE $4 THEN 2
                ELSE 1 END)::float4 AS rank, {id}, jsonb_build_object({extra}), count(*) OVER ()
             FROM {rows} AND ({title} ILIKE $4 OR {more} ILIKE $4 OR {id} = $5)
             ORDER BY rank DESC, lower({title}), {id} LIMIT {LIMIT}"
        );
        let rows: Vec<(f32, String, Value, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(access.owner)
            .bind(access.team.id)
            .bind(access.team.project_id)
            .bind(contains(text))
            .bind(text)
            .fetch_all(&context.postgres)
            .await?;
        counts.insert((*name).into(), rows.first().map_or(0, |row| row.3).into());
        found.extend(rows.into_iter().map(|(rank, id, extra, _)| {
            let row = json!({"type": name, "result_id": id, "extra_fields": extra, "rank": rank});
            (rank, row)
        }));
    }
    if counts.is_empty()
        && let Some(refused) = refused
    {
        return Err(refused);
    }
    // Stable, so kinds stay in their order among equals.
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.truncate(LIMIT * 4);
    let results: Vec<_> = found.into_iter().map(|(_, row)| row).collect();
    Ok(Json(json!({"results": results, "counts": counts})))
}
