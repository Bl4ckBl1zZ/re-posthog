//! The same flag in the other projects of an organisation, and the flags that need one.

use std::collections::BTreeMap;

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};

use crate::api::{Params, QueryOf, access};
use crate::record::{Record, columns};

const TAG: &str = "feature_flags";
const MOST_KEYS: usize = 100;
/// Of an organisation. More would make a table that nobody reads.
const MOST_TEAMS: i64 = 100;

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AcrossQuery {
    /// Keys of flags, at most 100. A JSON list.
    keys: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ProjectOfFlags {
    /// The id in addresses and in the API.
    id: i64,
    name: String,
}

/// A flag in one of the projects.
#[derive(Debug, Serialize, ToSchema)]
pub struct FlagThere {
    id: i64,
    team_id: i64,
    key: String,
    name: String,
    active: bool,
    archived: bool,
    /// Conditions and variants, without payloads.
    #[schema(value_type = Object)]
    filters: Value,
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Across {
    /// Those of the organisation that the caller can see. This one is the first.
    projects: Vec<ProjectOfFlags>,
    flags: Vec<FlagThere>,
}

/// Flags with the same keys in all projects of the organisation that the caller can see.
#[utoipa::path(get, path = "/api/projects/{team_id}/feature_flags/across_projects",
    operation_id = "listFeatureFlagsAcrossProjects", tag = TAG,
    params(("team_id" = i64, Path), AcrossQuery), responses((status = 200, body = Across)))]
pub async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<AcrossQuery>,
    headers: HeaderMap,
) -> Result<Json<Across>, ApiError> {
    let own = access(&context, &headers, team, false).await?;
    let keys: Vec<String> = serde_json::from_str(&query.keys)
        .map_err(|_| ApiError::invalid("keys", "A JSON list of keys is needed."))?;
    if keys.len() > MOST_KEYS {
        let detail = format!("At most {MOST_KEYS} keys.");
        return Err(ApiError::invalid("keys", detail));
    }
    // An environment that is not alone in its project is named with it.
    let teams: Vec<(i64, String)> = sqlx::query_as(
        "SELECT t.id, CASE WHEN count(*) OVER (PARTITION BY p.id) > 1 \
           THEN p.name || ' / ' || t.name ELSE p.name END \
         FROM teams t JOIN projects p ON p.id = t.project_id \
         JOIN live_teams l ON l.id = t.id WHERE p.organization_id = $1 \
         ORDER BY t.id = $3 DESC, lower(p.name), t.id LIMIT $2",
    )
    .bind(own.team.organization_id)
    .bind(MOST_TEAMS)
    .bind(own.team.id)
    .fetch_all(&context.postgres)
    .await?;
    let mut projects = Vec::new();
    for (id, name) in teams {
        // The rules for a private project and for keys are those of every other request.
        match access(&context, &headers, id, false).await {
            Ok(_) => projects.push(ProjectOfFlags { id, name }),
            Err(ApiError::NotFound | ApiError::Forbidden | ApiError::Refused(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let ids: Vec<i64> = projects.iter().map(|project| project.id).collect();
    const FIND: &str = concat!(
        "SELECT ",
        columns!(),
        " FROM feature_flags WHERE team_id = ANY($1) AND key = ANY($2) AND deleted_at IS NULL \
         ORDER BY team_id, id"
    );
    let found: Vec<Record> = sqlx::query_as(FIND)
        .bind(&ids)
        .bind(&keys)
        .fetch_all(&context.postgres)
        .await?;
    let shown = found.into_iter().map(|flag| {
        let mut filters = flag.visible_filters();
        if let Some(filters) = filters.as_object_mut() {
            filters.remove("payloads");
        }
        FlagThere {
            id: flag.id,
            team_id: flag.team_id,
            key: flag.key,
            name: flag.name,
            active: flag.active,
            archived: flag.archived,
            filters,
            created_by: flag.created_by,
            created_at: flag.created_at,
            updated_at: flag.updated_at,
        }
    });
    let flags = shown.collect();
    Ok(Json(Across { projects, flags }))
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct Dependent {
    id: i64,
    key: String,
    name: String,
    /// Only enabled ones keep a flag from being disabled or deleted.
    active: bool,
}

/// The flags with a condition on another one, by its id.
pub async fn dependents_of(
    context: &Context,
    team: TeamId,
    flags: &[i64],
) -> Result<BTreeMap<i64, Vec<Dependent>>, ApiError> {
    #[derive(sqlx::FromRow)]
    struct Row {
        needs: String,
        #[sqlx(flatten)]
        dependent: Dependent,
    }
    let names: Vec<String> = flags.iter().map(i64::to_string).collect();
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT DISTINCT property ->> 'key' AS needs, f.id, f.key, f.name, f.active \
         FROM feature_flags f CROSS JOIN LATERAL \
           jsonb_path_query(f.filters, '$.groups[*].properties[*] ? (@.type == \"flag\")') \
           AS property \
         WHERE f.team_id = $1 AND f.deleted_at IS NULL AND property ->> 'key' = ANY($2) \
         ORDER BY f.key, f.id",
    )
    .bind(team)
    .bind(&names)
    .fetch_all(&context.postgres)
    .await?;
    let mut found: BTreeMap<i64, Vec<Dependent>> = BTreeMap::new();
    for row in rows {
        if let Ok(id) = row.needs.parse() {
            found.entry(id).or_default().push(row.dependent);
        }
    }
    Ok(found)
}

/// The flags that have a condition on this one.
#[utoipa::path(get, path = "/api/projects/{team_id}/feature_flags/{id}/dependent_flags",
    operation_id = "listDependentFeatureFlags", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Vec<Dependent>)))]
pub async fn dependents(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<Vec<Dependent>>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    Record::find(&context.postgres, access.team.id, id).await?;
    let mut found = dependents_of(&context, access.team.id, &[id]).await?;
    Ok(Json(found.remove(&id).unwrap_or_default()))
}

/// An insight that filters by a flag, or shows its results side by side.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub struct RelatedInsight {
    short_id: String,
    name: String,
    description: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

/// The newest five saved insights that use this flag. Needs access to insights as well.
#[utoipa::path(get, path = "/api/projects/{team_id}/feature_flags/{id}/related_insights",
    operation_id = "listInsightsOfFeatureFlag", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Vec<RelatedInsight>)))]
pub async fn related_insights(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<Vec<RelatedInsight>>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let insights = Scope::read("insight");
    context.auth.team(&headers, TeamId(team), insights).await?;
    let flag = Record::find(&context.postgres, access.team.id, id).await?;
    // As a text of JSON, with its quotes: `a` is not in `ab`.
    let property = serde_json::to_string(&format!("$feature/{}", flag.key));
    let property = property.map_err(ApiError::internal)?;
    let found = sqlx::query_as(
        "SELECT short_id, name, description, created_at, updated_at FROM insights \
         WHERE team_id = $1 AND deleted_at IS NULL AND saved \
         AND strpos(query::text, $2) > 0 ORDER BY created_at DESC, id DESC LIMIT 5",
    )
    .bind(access.team.id)
    .bind(property)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(found))
}
