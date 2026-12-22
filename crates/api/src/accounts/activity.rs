//! Who changed what. Entries hold ids and names of fields, never addresses,
//! tokens or values.

use app_core::activity::{Entry, record};
use app_core::auth::{Level, Scope};
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::UserId;
use axum::Json;
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::http::{Ids, Params, Service};
use super::organizations::UserBasic;

/// A change to an organisation, not to one of its environments.
pub async fn record_in_organization(
    db: &mut PgConnection,
    organization: Uuid,
    user: i64,
    scope: &str,
    item: impl ToString,
    action: &str,
    detail: Value,
) -> Result<(), sqlx::Error> {
    let entry = Entry {
        organization,
        team: None,
        user: Some(UserId(user)),
        scope,
        item: &item.to_string(),
        action,
        detail,
    };
    record(db, entry).await
}

/// For changes to an account or a personal key: an entry in each organisation of the
/// user that is one of `among`.
pub async fn record_for_user(
    db: &mut PgConnection,
    user: i64,
    scope: &str,
    item: &str,
    action: &str,
    detail: Value,
    among: &[Uuid],
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO activity_log (organization_id, user_id, scope, item_id, action, detail)
         SELECT organization_id, $1, $2, $3, $4, $5 FROM organization_members
         WHERE user_id = $1 AND organization_id = ANY($6)",
    )
    .bind(user)
    .bind(scope)
    .bind(item)
    .bind(action)
    .bind(detail)
    .bind(among)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Activity {
    id: i64,
    /// Null if the user no longer belongs to the organisation.
    #[sqlx(json(nullable))]
    user: Option<UserBasic>,
    organization_id: Uuid,
    /// The environment.
    team_id: Option<i64>,
    /// Kind of object, such as `Project`.
    scope: String,
    item_id: String,
    #[sqlx(rename = "action")]
    activity: String,
    #[schema(value_type = Object)]
    detail: Value,
    created_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct ActivityList {
    /// Newest first. Pass the last `id` as `before` for the next ones.
    results: Vec<Activity>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ActivityFilter {
    scope: Option<String>,
    item_id: Option<String>,
    /// Only entries older than the one with this id.
    before: Option<i64>,
    /// Default 100, at most 500.
    limit: Option<i64>,
}

async fn list(
    pool: &sqlx::PgPool,
    organization: Uuid,
    teams: Option<Vec<i64>>,
    filter: ActivityFilter,
) -> Result<Json<ActivityList>, ApiError> {
    let results = sqlx::query_as(
        "SELECT a.id, a.organization_id, a.team_id, a.scope,
                a.item_id, a.action, a.detail, a.created_at,
                CASE WHEN u.id IS NOT NULL THEN jsonb_build_object(
                    'uuid', u.uuid, 'name', u.name, 'email', u.email) END AS \"user\"
         FROM activity_log a
         LEFT JOIN organization_members m
             ON m.organization_id = a.organization_id AND m.user_id = a.user_id
         LEFT JOIN users u ON u.id = m.user_id
         WHERE a.organization_id = $1
             AND ($2::bigint[] IS NULL OR a.team_id = ANY($2))
             AND ($3::text IS NULL OR a.scope = $3)
             AND ($4::text IS NULL OR a.item_id = $4)
             AND ($5::bigint IS NULL OR a.id < $5)
         ORDER BY a.id DESC LIMIT $6",
    )
    .bind(organization)
    .bind(teams)
    .bind(filter.scope)
    .bind(filter.item_id)
    .bind(filter.before)
    .bind(filter.limit.unwrap_or(100).clamp(1, 500))
    .fetch_all(pool)
    .await?;
    Ok(Json(ActivityList { results }))
}

/// What happened in the organisation. For admins, since it names private projects.
#[utoipa::path(get, path = "/api/organizations/{organization}/activity_log/",
    operation_id = "listOrganizationActivity", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`"), ActivityFilter),
    responses((status = 200, body = ActivityList), (status = "4XX", body = ErrorBody)))]
pub async fn organization_activity(
    Service(accounts): Service,
    headers: HeaderMap,
    Ids(organization): Ids<String>,
    Params(filter): Params<ActivityFilter>,
) -> Result<Json<ActivityList>, ApiError> {
    let scope = Scope::read("activity_log");
    let access = accounts
        .organization(&headers, &organization, scope, Level::Admin)
        .await?;
    list(&accounts.pool, access.id, None, filter).await
}

/// What happened in the environments of the project.
#[utoipa::path(get, path = "/api/projects/{project}/activity_log/",
    operation_id = "listProjectActivity", tag = "projects",
    params(("project" = String, Path, description = "Id, or `@current`"), ActivityFilter),
    responses((status = 200, body = ActivityList), (status = "4XX", body = ErrorBody)))]
pub async fn project_activity(
    Service(accounts): Service,
    headers: HeaderMap,
    Ids(project): Ids<String>,
    Params(filter): Params<ActivityFilter>,
) -> Result<Json<ActivityList>, ApiError> {
    let scope = Scope::read("activity_log");
    let access = accounts
        .project_access(&headers, &project, scope, Level::Member)
        .await?;
    let teams = access.reachable_teams();
    list(&accounts.pool, access.organization_id, Some(teams), filter).await
}
