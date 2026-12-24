//! Invites to someone who is signed in, so that they need not look for the mail.
//!
//! They count only for a confirmed address: without the link in the mail nothing else shows
//! that the invite was meant for this person.

use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use utoipa::ToSchema;
use uuid::Uuid;

use super::activity::record_in_organization;
use super::change::{Hold, hold_caller, lock_organization};
use super::http::{Ids, SUCCESS, Service, Success};
use super::login::{join_projects, projects_of_invite};
use super::me::session_of;
use super::organizations::person_name;

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct OwnInvite {
    id: Uuid,
    organization_id: Uuid,
    organization_name: String,
    /// 1 member, 8 admin, 15 owner.
    level: i16,
    /// Name of who has sent it, if the account is still there.
    invited_by: Option<String>,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
}

/// Those for the address of the caller that can be accepted.
#[utoipa::path(get, path = "/api/users/{user}/invites/", operation_id = "listOwnInvites",
    tag = "users", params(("user" = String, Path, description = "`@me`")),
    responses((status = 200, body = Vec<OwnInvite>), (status = "4XX", body = ErrorBody)))]
pub async fn list(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<Vec<OwnInvite>>, ApiError> {
    let (caller, _) = session_of(&accounts, &headers, &id, false).await?;
    let invites = sqlx::query_as(
        "SELECT i.id, i.organization_id, o.name AS organization_name, i.level,
             (SELECT coalesce(nullif(name, ''), email) FROM users WHERE id = i.created_by)
                 AS invited_by, i.created_at, i.expires_at
         FROM organization_invites i JOIN organizations o ON o.id = i.organization_id
         JOIN users u ON u.id = $1 AND u.email_verified_at IS NOT NULL
             AND lower(u.email) = lower(i.email)
         WHERE i.expires_at > now() AND o.deletion_requested_at IS NULL
             AND address_allowed(i.email, o.allowed_domains)
             AND NOT EXISTS (SELECT FROM organization_members m
                 WHERE m.organization_id = o.id AND m.user_id = u.id)
         ORDER BY i.created_at DESC, i.id",
    )
    .bind(caller.user_id)
    .fetch_all(&accounts.pool)
    .await?;
    Ok(Json(invites))
}

#[derive(sqlx::FromRow)]
struct Found {
    organization_id: Uuid,
    email: String,
    level: i16,
}

/// Joins the organisation, which becomes the current one.
#[utoipa::path(post, path = "/api/users/{user}/invites/{invite}/", operation_id = "acceptOwnInvite",
    tag = "users",
    params(("user" = String, Path, description = "`@me`"), ("invite" = Uuid, Path)),
    responses((status = 200, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn accept(
    Service(accounts): Service,
    Ids((id, invite)): Ids<(String, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<Success>, ApiError> {
    let (mut caller, _) = session_of(&accounts, &headers, &id, true).await?;
    let found: Option<Found> = sqlx::query_as(
        "SELECT i.organization_id, i.email, i.level FROM organization_invites i
         JOIN organizations o ON o.id = i.organization_id
         JOIN users u ON u.id = $2 AND u.email_verified_at IS NOT NULL
             AND lower(u.email) = lower(i.email)
         WHERE i.id = $1 AND i.expires_at > now() AND o.deletion_requested_at IS NULL",
    )
    .bind(invite)
    .bind(caller.user_id)
    .fetch_optional(&accounts.pool)
    .await?;
    let Found {
        organization_id,
        email,
        level,
    } = found.ok_or(ApiError::NotFound)?;
    let mut db = accounts.pool.begin().await?;
    lock_organization(&mut db, organization_id, Hold::Changed).await?;
    // Whoever lost the account or the address in the meantime must not join with it.
    hold_caller(&mut db, &mut caller, true).await?;
    accounts.may_join(&mut db, caller.user_id, &email).await?;
    let fits = "SELECT address_allowed($2, allowed_domains) FROM organizations WHERE id = $1";
    let fits = sqlx::query_scalar(fits).bind(organization_id).bind(&email);
    let fits: bool = fits.fetch_one(&mut *db).await?;
    if !fits {
        return Err(ApiError::Refused(
            "This organization only lets in people with an address of its own domains.",
        ));
    }
    // They go with the invite.
    let projects = projects_of_invite(&mut db, invite).await?;
    // The second of two requests waits here and then finds nothing. With the level that it has
    // now: somebody can have sent another one instead.
    let used = sqlx::query("DELETE FROM organization_invites WHERE id = $1 AND level = $2")
        .bind(invite)
        .bind(level)
        .execute(&mut *db)
        .await?;
    if used.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let joined = sqlx::query(
        "INSERT INTO organization_members (organization_id, user_id, level)
         VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(organization_id)
    .bind(caller.user_id)
    .bind(level)
    .execute(&mut *db)
    .await?;
    if joined.rows_affected() == 0 {
        return Err(ApiError::Conflict("You are already a member.".into()));
    }
    join_projects(&mut db, organization_id, caller.user_id, projects).await?;
    sqlx::query("UPDATE users SET last_organization_id = $1, last_team_id = NULL WHERE id = $2")
        .bind(organization_id)
        .bind(caller.user_id)
        .execute(&mut *db)
        .await?;
    let (user, kind) = (caller.user_id, "OrganizationMembership");
    let detail = json!({ "name": person_name(&mut db, user).await?, "level": level });
    record_in_organization(&mut db, organization_id, user, kind, user, "joined", detail).await?;
    db.commit().await?;
    accounts.tell_of_new_member(organization_id, user);
    Ok(SUCCESS)
}

/// The invite is gone, also for whoever has its link.
#[utoipa::path(delete, path = "/api/users/{user}/invites/{invite}/",
    operation_id = "declineOwnInvite", tag = "users",
    params(("user" = String, Path, description = "`@me`"), ("invite" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn decline(
    Service(accounts): Service,
    Ids((id, invite)): Ids<(String, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let (mut caller, _) = session_of(&accounts, &headers, &id, true).await?;
    let mut db = accounts.pool.begin().await?;
    // The session can have ended in the meantime.
    hold_caller(&mut db, &mut caller, true).await?;
    let gone = sqlx::query(
        "DELETE FROM organization_invites i USING users u
         WHERE i.id = $1 AND u.id = $2 AND u.email_verified_at IS NOT NULL
             AND lower(u.email) = lower(i.email)",
    )
    .bind(invite)
    .bind(caller.user_id)
    .execute(&mut *db)
    .await?;
    if gone.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
