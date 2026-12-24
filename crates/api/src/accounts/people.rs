//! What administrators need to know about a member: the projects that they were added to, and
//! what is theirs before they are removed.

use app_core::auth::{Level, Scope};
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use super::http::{Ids, Service};

/// Somebody who was added to a project.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct ProjectAccess {
    project_id: i64,
    user: Uuid,
    /// May change the project and its members.
    is_admin: bool,
}

#[derive(Serialize, ToSchema)]
pub struct ProjectAccessList {
    /// Only who is listed in a project. Administrators of the organisation can open all, and
    /// everybody those that are not private.
    results: Vec<ProjectAccess>,
}

/// Who was added to which project. Needs an admin, who can open them all.
#[utoipa::path(get, path = "/api/organizations/{organization}/project_members/",
    operation_id = "listOrganizationProjectMembers", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`")),
    responses((status = 200, body = ProjectAccessList), (status = "4XX", body = ErrorBody)))]
pub async fn project_access(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<ProjectAccessList>, ApiError> {
    let scope = Scope::read("organization_member");
    let access = accounts.organization(&headers, &id, scope, Level::Admin);
    let results = sqlx::query_as(
        "SELECT m.project_id, u.uuid AS \"user\", m.is_admin
         FROM project_members m JOIN projects p ON p.id = m.project_id
         JOIN users u ON u.id = m.user_id
         WHERE p.organization_id = $1 AND p.deletion_requested_at IS NULL
         ORDER BY m.project_id, u.id",
    )
    .bind(access.await?.id)
    .fetch_all(&accounts.pool)
    .await?;
    Ok(Json(ProjectAccessList { results }))
}

/// An insight, a dashboard, a recording or a subscription.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Belonging {
    team_id: i64,
    project_name: String,
    /// `Insight`, `Dashboard`, `Replay` or `Subscription`.
    scope: String,
    /// As in the address of its page. For a subscription that of the insight or dashboard.
    item_id: String,
    name: String,
    created_at: DateTime<Utc>,
}

/// Works in place of the member, wherever it is used.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct MemberKey {
    label: String,
    mask_value: String,
    last_used_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, ToSchema)]
pub struct Belongings {
    /// Links for people without an account. They go on working.
    shared: Vec<Belonging>,
    /// They go on sending.
    subscriptions: Vec<Belonging>,
    /// Personal keys that reach this organisation. They stop at once.
    api_keys: Vec<MemberKey>,
}

/// What to look at before a member is removed. Needs an admin, or `user` is the caller.
#[utoipa::path(get, path = "/api/organizations/{organization}/members/{user}/belongings/",
    operation_id = "getMemberBelongings", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`"),
        ("user" = String, Path, description = "Uuid, or `@me`")),
    responses((status = 200, body = Belongings), (status = "4XX", body = ErrorBody)))]
pub async fn belongings(
    Service(accounts): Service,
    Ids((id, user)): Ids<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<Belongings>, ApiError> {
    let scope = Scope::read("organization_member");
    let access = accounts
        .organization(&headers, &id, scope, Level::Member)
        .await?;
    let (organization, caller) = (access.id, access.caller.user_id);
    let mut db = accounts.pool.acquire().await?;
    let found = super::organizations::find_member(&mut db, organization, caller, &user);
    let (user, level) = found.await?;
    if user != caller && (access.level < Level::Admin || level > access.level) {
        return Err(ApiError::Forbidden);
    }
    let shared = sqlx::query_as(
        "SELECT l.team_id, p.name AS project_name, l.created_at,
             CASE WHEN l.insight_id IS NOT NULL THEN 'Insight'
                 WHEN l.dashboard_id IS NOT NULL THEN 'Dashboard' ELSE 'Replay' END AS scope,
             coalesce(i.short_id, d.id::text, l.recording_session_id) AS item_id,
             coalesce(nullif(i.name, ''), nullif(d.name, ''), '') AS name
         FROM shared_links l
         JOIN live_teams t ON t.id = l.team_id JOIN projects p ON p.id = t.project_id
         LEFT JOIN insights i ON i.id = l.insight_id
         LEFT JOIN dashboards d ON d.id = l.dashboard_id
         WHERE l.created_by = $1 AND p.organization_id = $2 AND l.enabled
             AND (l.expires_at IS NULL OR l.expires_at > now())
             AND i.deleted_at IS NULL AND d.deleted_at IS NULL
         ORDER BY l.created_at DESC LIMIT 200",
    )
    .bind(user)
    .bind(organization)
    .fetch_all(&mut *db)
    .await?;
    let subscriptions = sqlx::query_as(
        "SELECT s.team_id, p.name AS project_name, s.created_at, 'Subscription' AS scope,
             coalesce(i.short_id, d.id::text) AS item_id,
             coalesce(nullif(s.title, ''), nullif(i.name, ''), nullif(d.name, ''), '') AS name
         FROM subscriptions s
         JOIN live_teams t ON t.id = s.team_id JOIN projects p ON p.id = t.project_id
         LEFT JOIN insights i ON i.id = s.insight_id
         LEFT JOIN dashboards d ON d.id = s.dashboard_id
         WHERE s.created_by = $1 AND p.organization_id = $2 AND s.enabled AND NOT s.deleted
         ORDER BY s.created_at DESC LIMIT 200",
    )
    .bind(user)
    .bind(organization)
    .fetch_all(&mut *db)
    .await?;
    let api_keys = sqlx::query_as(
        "SELECT label, mask_value, last_used_at FROM personal_api_keys
         WHERE user_id = $1 AND (expires_at IS NULL OR expires_at > now())
             AND (scoped_organizations IS NULL OR $2 = ANY(scoped_organizations))
             AND (scoped_teams IS NULL OR EXISTS (
                 SELECT 1 FROM teams t JOIN projects p ON p.id = t.project_id
                 WHERE t.id = ANY(scoped_teams) AND p.organization_id = $2))
         ORDER BY created_at DESC, id",
    )
    .bind(user)
    .bind(organization)
    .fetch_all(&mut *db)
    .await?;
    Ok(Json(Belongings {
        shared,
        subscriptions,
        api_keys,
    }))
}
