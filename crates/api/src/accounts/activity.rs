//! Who changed what. Entries hold ids and names of fields, never addresses,
//! tokens or values.

use app_core::error::ApiError;
use axum::Json;
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use app_core::auth::{Level, Scope};
use app_core::error::ErrorBody;

use super::http::{Ids, Params, Service};

pub struct Entry<'a> {
    pub organization: Uuid,
    pub team: Option<i64>,
    pub user: i64,
    pub scope: &'a str,
    pub item: String,
    pub action: &'a str,
    pub detail: Value,
}

/// Part of the transaction that makes the change.
pub async fn record(db: &mut PgConnection, entry: Entry<'_>) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO activity_log
            (organization_id, team_id, user_id, scope, item_id, action, detail)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(entry.organization)
    .bind(entry.team)
    .bind(entry.user)
    .bind(entry.scope)
    .bind(entry.item)
    .bind(entry.action)
    .bind(entry.detail)
    .execute(db)
    .await?;
    Ok(())
}

/// For changes to an account or a personal key: an entry in every organisation
/// of the user, or in those of `only`.
pub async fn record_for_user(
    db: &mut PgConnection,
    user: i64,
    scope: &str,
    item: &str,
    action: &str,
    only: Option<&[Uuid]>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO activity_log (organization_id, user_id, scope, item_id, action)
         SELECT organization_id, $1, $2, $3, $4 FROM organization_members
         WHERE user_id = $1 AND ($5::uuid[] IS NULL OR organization_id = ANY($5))",
    )
    .bind(user)
    .bind(scope)
    .bind(item)
    .bind(action)
    .bind(only)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Serialize, ToSchema)]
pub struct ActivityUser {
    uuid: Uuid,
    name: String,
    email: String,
}

#[derive(Serialize, ToSchema)]
pub struct Activity {
    id: i64,
    /// Null if the user no longer belongs to the organisation.
    user: Option<ActivityUser>,
    organization_id: Uuid,
    /// The environment.
    team_id: Option<i64>,
    /// Kind of object, such as `Project`.
    scope: String,
    item_id: String,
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

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    uuid: Option<Uuid>,
    name: Option<String>,
    email: Option<String>,
    organization_id: Uuid,
    team_id: Option<i64>,
    scope: String,
    item_id: String,
    action: String,
    detail: Value,
    created_at: DateTime<Utc>,
}

async fn list(
    pool: &sqlx::PgPool,
    organization: Uuid,
    teams: Option<Vec<i64>>,
    filter: ActivityFilter,
) -> Result<Json<ActivityList>, ApiError> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT a.id, u.uuid, u.name, u.email, a.organization_id, a.team_id, a.scope,
                a.item_id, a.action, a.detail, a.created_at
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
    let activity = |row: Row| Activity {
        id: row.id,
        user: match (row.uuid, row.name, row.email) {
            (Some(uuid), Some(name), Some(email)) => Some(ActivityUser { uuid, name, email }),
            _ => None,
        },
        organization_id: row.organization_id,
        team_id: row.team_id,
        scope: row.scope,
        item_id: row.item_id,
        activity: row.action,
        detail: row.detail,
        created_at: row.created_at,
    };
    let results = rows.into_iter().map(activity).collect();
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
