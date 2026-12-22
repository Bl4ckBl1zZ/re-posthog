//! Organisations, their members and invites.

use app_core::auth::{Level, Scope};
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use super::Accounts;
use super::access::{Caller, level};
use super::activity::{Entry, record};
use super::crypto::{random_token, sha256};
use super::http::{Body, Ids, Page, Paging, Params, Service};
use super::login::{MAILED, clean_email, clean_name, level_input};
use super::mail::Mail;
use super::projects::{EnvironmentBasic, Project};

/// As in PostHog.
const INVITE_DAYS: i32 = 3;

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct OrganizationBasic {
    pub id: Uuid,
    name: String,
    slug: String,
    /// 1 member, 8 admin, 15 owner.
    membership_level: i16,
}

#[derive(Serialize, ToSchema)]
pub struct Organization {
    id: Uuid,
    name: String,
    slug: String,
    created_at: DateTime<Utc>,
    /// 1 member, 8 admin, 15 owner.
    membership_level: i16,
    /// Members without a second factor cannot access the organisation.
    enforce_2fa: bool,
    member_count: i64,
    /// Those that the caller can see.
    projects: Vec<Project>,
    /// The environments of `projects`.
    teams: Vec<EnvironmentBasic>,
}

#[derive(sqlx::FromRow)]
struct OrganizationRow {
    name: String,
    slug: String,
    created_at: DateTime<Utc>,
    enforce_2fa: bool,
    level: i16,
    member_count: i64,
}

impl Accounts {
    /// All organisations of the caller that the credential may reach.
    pub async fn organizations_of(
        &self,
        caller: &Caller,
    ) -> Result<Vec<OrganizationBasic>, ApiError> {
        let mut all: Vec<OrganizationBasic> = sqlx::query_as(
            "SELECT o.id, o.name, o.slug, m.level AS membership_level
             FROM organization_members m JOIN organizations o ON o.id = m.organization_id
             WHERE m.user_id = $1 ORDER BY o.name, o.id",
        )
        .bind(caller.user_id)
        .fetch_all(&self.pool)
        .await?;
        all.retain(|organization| caller.reaches_organization(organization.id));
        Ok(all)
    }

    /// `None` if the caller is no member, or lacks a second factor that the
    /// organisation requires.
    pub async fn organization_details(
        &self,
        caller: &Caller,
        id: Uuid,
    ) -> Result<Option<Organization>, ApiError> {
        let row: Option<OrganizationRow> = sqlx::query_as(
            "SELECT o.name, o.slug, o.created_at, o.enforce_2fa, m.level,
                 (SELECT count(*) FROM organization_members
                  WHERE organization_id = o.id) AS member_count
             FROM organizations o
             JOIN organization_members m ON m.organization_id = o.id AND m.user_id = $2
             WHERE o.id = $1",
        )
        .bind(id)
        .bind(caller.user_id)
        .fetch_optional(&self.pool)
        .await?;
        let row = row.filter(|row| caller.has_2fa || !row.enforce_2fa);
        let Some(row) = row.filter(|_| caller.reaches_organization(id)) else {
            return Ok(None);
        };
        let projects = self.visible_projects(caller, Some(id), None).await?;
        let teams = projects.iter().flat_map(|project| &project.environments);
        Ok(Some(Organization {
            id,
            name: row.name,
            slug: row.slug,
            created_at: row.created_at,
            membership_level: row.level,
            enforce_2fa: row.enforce_2fa,
            member_count: row.member_count,
            teams: teams.cloned().collect(),
            projects,
        }))
    }
}

/// With its first owner.
pub async fn insert_organization(
    db: &mut Transaction<'_, Postgres>,
    user_id: i64,
    name: &str,
) -> Result<Uuid, sqlx::Error> {
    let base = slug(name);
    let mut candidate = base.clone();
    let id: Uuid = loop {
        let inserted = sqlx::query_scalar(
            "INSERT INTO organizations (name, slug) VALUES ($1, $2)
             ON CONFLICT (slug) DO NOTHING RETURNING id",
        )
        .bind(name)
        .bind(&candidate)
        .fetch_optional(&mut **db)
        .await?;
        if let Some(id) = inserted {
            break id;
        }
        let suffix = random_token("").to_lowercase();
        candidate = format!("{base}-{}", &suffix[..6]);
    };
    sqlx::query(
        "INSERT INTO organization_members (organization_id, user_id, level) VALUES ($1, $2, 15)",
    )
    .bind(id)
    .bind(user_id)
    .execute(&mut **db)
    .await?;
    sqlx::query("UPDATE users SET last_organization_id = $1, last_team_id = NULL WHERE id = $2")
        .bind(id)
        .bind(user_id)
        .execute(&mut **db)
        .await?;
    let entry = entry(id, user_id, "Organization", id, "created", json!({}));
    record(db, entry).await?;
    Ok(id)
}

fn slug(name: &str) -> String {
    let dashed: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let words: Vec<_> = dashed.split('-').filter(|word| !word.is_empty()).collect();
    let slug: String = words.join("-").chars().take(48).collect();
    if slug.is_empty() {
        "organization".into()
    } else {
        slug
    }
}

fn entry<'a>(
    organization: Uuid,
    user: i64,
    scope: &'a str,
    item: impl ToString,
    action: &'a str,
    detail: serde_json::Value,
) -> Entry<'a> {
    Entry {
        organization,
        team: None,
        user,
        scope,
        item: item.to_string(),
        action,
        detail,
    }
}

/// The organisations of the caller.
#[utoipa::path(get, path = "/api/organizations/", operation_id = "listOrganizations",
    tag = "organizations", params(Paging),
    responses((status = 200, body = Page<OrganizationBasic>), (status = "4XX", body = ErrorBody)))]
pub async fn list(
    Service(accounts): Service,
    headers: HeaderMap,
    Params(paging): Params<Paging>,
) -> Result<Json<Page<OrganizationBasic>>, ApiError> {
    let caller = accounts.caller(&headers, Scope::read("organization"));
    let all = accounts.organizations_of(&caller.await?).await?;
    let url = accounts.site.clone() + "/api/organizations/";
    Ok(Page::new(all, &paging, &url))
}

#[derive(Deserialize, ToSchema)]
pub struct CreateOrganization {
    name: String,
}

/// Only for those who manage the instance, and with a session.
#[utoipa::path(post, path = "/api/organizations/", operation_id = "createOrganization",
    tag = "organizations", request_body = CreateOrganization,
    responses((status = 201, body = Organization), (status = "4XX", body = ErrorBody)))]
pub async fn create(
    Service(accounts): Service,
    headers: HeaderMap,
    Body(input): Body<CreateOrganization>,
) -> Result<(StatusCode, Json<Organization>), ApiError> {
    let caller = accounts.signed_in(&headers, true).await?;
    if !caller.is_instance_admin {
        return Err(ApiError::Forbidden);
    }
    let name = clean_name("name", &input.name)?;
    let mut db = accounts.pool.begin().await?;
    let id = insert_organization(&mut db, caller.user_id, &name).await?;
    db.commit().await?;
    let organization = accounts.organization_details(&caller, id).await?;
    let organization = organization.ok_or(ApiError::NotFound)?;
    Ok((StatusCode::CREATED, Json(organization)))
}

#[utoipa::path(get, path = "/api/organizations/{organization}/", operation_id = "getOrganization",
    tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`")),
    responses((status = 200, body = Organization), (status = "4XX", body = ErrorBody)))]
pub async fn retrieve(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<Organization>, ApiError> {
    let scope = Scope::read("organization");
    let access = accounts
        .organization(&headers, &id, scope, Level::Member)
        .await?;
    let organization = accounts.organization_details(&access.caller, access.id);
    organization.await?.map(Json).ok_or(ApiError::NotFound)
}

#[derive(Deserialize, ToSchema)]
pub struct UpdateOrganization {
    name: Option<String>,
    /// Only someone with a second factor can turn this on.
    enforce_2fa: Option<bool>,
}

/// Needs an admin.
#[utoipa::path(patch, path = "/api/organizations/{organization}/",
    operation_id = "updateOrganization", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`")),
    request_body = UpdateOrganization,
    responses((status = 200, body = Organization), (status = "4XX", body = ErrorBody)))]
pub async fn update(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<UpdateOrganization>,
) -> Result<Json<Organization>, ApiError> {
    let scope = Scope::write("organization");
    let access = accounts
        .organization(&headers, &id, scope, Level::Admin)
        .await?;
    let name = input.name.map(|name| clean_name("name", &name));
    let name = name.transpose()?;
    if input.enforce_2fa == Some(true) && !access.caller.has_2fa {
        let detail = "Turn on two-factor authentication for yourself first.";
        return Err(ApiError::invalid("enforce_2fa", detail));
    }
    let changes = json!({ "name": name.is_some(), "enforce_2fa": input.enforce_2fa });
    let mut db = accounts.pool.begin().await?;
    sqlx::query(
        "UPDATE organizations SET name = coalesce($2, name),
             enforce_2fa = coalesce($3, enforce_2fa) WHERE id = $1",
    )
    .bind(access.id)
    .bind(name)
    .bind(input.enforce_2fa)
    .execute(&mut *db)
    .await?;
    let user = access.caller.user_id;
    let entry = entry(
        access.id,
        user,
        "Organization",
        access.id,
        "updated",
        changes,
    );
    record(&mut db, entry).await?;
    db.commit().await?;
    let organization = accounts.organization_details(&access.caller, access.id);
    organization.await?.map(Json).ok_or(ApiError::NotFound)
}

/// Deletes the organisation with its projects, settings and tokens. Needs an
/// owner with a session. Captured events are not removed by this.
#[utoipa::path(delete, path = "/api/organizations/{organization}/",
    operation_id = "deleteOrganization", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`")),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn delete(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let scope = Scope::write("organization");
    let access = accounts
        .organization(&headers, &id, scope, Level::Owner)
        .await?;
    if access.caller.key().is_some() {
        return Err(ApiError::Forbidden);
    }
    let teams = accounts.team_tokens(None, Some(access.id)).await?;
    sqlx::query("DELETE FROM organizations WHERE id = $1")
        .bind(access.id)
        .execute(&accounts.pool)
        .await?;
    accounts.forget_teams(&teams).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, ToSchema)]
pub struct UserBasic {
    pub uuid: Uuid,
    pub name: String,
    pub email: String,
}

#[derive(Serialize, ToSchema)]
pub struct Member {
    id: Uuid,
    user: UserBasic,
    /// 1 member, 8 admin, 15 owner.
    level: i16,
    joined_at: DateTime<Utc>,
    is_2fa_enabled: bool,
}

#[derive(sqlx::FromRow)]
struct MemberRow {
    id: Uuid,
    uuid: Uuid,
    name: String,
    email: String,
    level: i16,
    joined_at: DateTime<Utc>,
    is_2fa_enabled: bool,
}

impl From<MemberRow> for Member {
    fn from(row: MemberRow) -> Self {
        Self {
            id: row.id,
            user: UserBasic {
                uuid: row.uuid,
                name: row.name,
                email: row.email,
            },
            level: row.level,
            joined_at: row.joined_at,
            is_2fa_enabled: row.is_2fa_enabled,
        }
    }
}

async fn members(
    pool: &sqlx::PgPool,
    organization: Uuid,
    user: Option<i64>,
) -> Result<Vec<Member>, ApiError> {
    let rows: Vec<MemberRow> = sqlx::query_as(
        "SELECT m.id, u.uuid, u.name, u.email, m.level, m.joined_at,
             EXISTS (SELECT 1 FROM totp_devices d
                 WHERE d.user_id = u.id AND d.confirmed_at IS NOT NULL) AS is_2fa_enabled
         FROM organization_members m JOIN users u ON u.id = m.user_id
         WHERE m.organization_id = $1 AND u.is_active AND ($2::bigint IS NULL OR u.id = $2)
         ORDER BY m.joined_at DESC, m.id",
    )
    .bind(organization)
    .bind(user)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Member::from).collect())
}

/// Every member can see the others.
#[utoipa::path(get, path = "/api/organizations/{organization}/members/",
    operation_id = "listMembers", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`"), Paging),
    responses((status = 200, body = Page<Member>), (status = "4XX", body = ErrorBody)))]
pub async fn list_members(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Params(paging): Params<Paging>,
) -> Result<Json<Page<Member>>, ApiError> {
    let scope = Scope::read("organization_member");
    let access = accounts
        .organization(&headers, &id, scope, Level::Member)
        .await?;
    let all = members(&accounts.pool, access.id, None).await?;
    let base = &accounts.site;
    let url = format!("{base}/api/organizations/{}/members/", access.id);
    Ok(Page::new(all, &paging, &url))
}

/// Holds the organisation, so that changes of members happen one after another,
/// and reads the caller's level again: it may have changed since the check.
async fn lock_members(
    db: &mut PgConnection,
    organization: Uuid,
    caller: i64,
) -> Result<Level, ApiError> {
    let locked = sqlx::query("SELECT 1 FROM organizations WHERE id = $1 FOR NO KEY UPDATE");
    locked.bind(organization).execute(&mut *db).await?;
    let own = member_level(db, organization, caller).await?;
    own.ok_or(ApiError::NotFound)
}

async fn member_level(
    db: &mut PgConnection,
    organization: Uuid,
    user: i64,
) -> Result<Option<Level>, sqlx::Error> {
    let query =
        "SELECT level FROM organization_members WHERE organization_id = $1 AND user_id = $2";
    let number: Option<i16> = sqlx::query_scalar(query)
        .bind(organization)
        .bind(user)
        .fetch_optional(db)
        .await?;
    Ok(number.map(level))
}

/// Id of the user behind `@me` or a uuid, with the level in the organisation.
async fn find_member(
    db: &mut PgConnection,
    organization: Uuid,
    caller: i64,
    user: &str,
) -> Result<(i64, Level), ApiError> {
    let uuid = match user {
        "@me" => None,
        user => Some(user.parse::<Uuid>().map_err(|_| ApiError::NotFound)?),
    };
    let row: Option<(i64, i16)> = sqlx::query_as(
        "SELECT m.user_id, m.level FROM organization_members m JOIN users u ON u.id = m.user_id
         WHERE m.organization_id = $1
             AND CASE WHEN $2::uuid IS NULL THEN u.id = $3 ELSE u.uuid = $2 END",
    )
    .bind(organization)
    .bind(uuid)
    .bind(caller)
    .fetch_optional(db)
    .await?;
    let (user, number) = row.ok_or(ApiError::NotFound)?;
    Ok((user, level(number)))
}

/// Fails if no other active owner is left. Only safe under `lock_members`.
async fn check_other_owner(
    db: &mut PgConnection,
    organization: Uuid,
    user: i64,
) -> Result<(), ApiError> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM organization_members m JOIN users u ON u.id = m.user_id
             WHERE m.organization_id = $1 AND m.level = 15 AND u.id <> $2 AND u.is_active)",
    )
    .bind(organization)
    .bind(user)
    .fetch_one(db)
    .await?;
    if exists {
        return Ok(());
    }
    let detail = "An organization needs an owner. Make someone else an owner first.";
    Err(ApiError::Conflict(detail.into()))
}

/// Invites give at most the level of the person who sent them.
async fn trim_invites(
    db: &mut PgConnection,
    organization: Uuid,
    user: i64,
    now: Option<Level>,
) -> Result<(), sqlx::Error> {
    // Only admins can invite.
    let allowed = now.filter(|level| *level >= Level::Admin);
    sqlx::query(
        "DELETE FROM organization_invites
         WHERE organization_id = $1 AND created_by = $2 AND level > $3",
    )
    .bind(organization)
    .bind(user)
    .bind(allowed.map_or(0, |level| level as i16))
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Deserialize, ToSchema)]
pub struct UpdateMember {
    /// 1 member, 8 admin, 15 owner. Not above the caller's own.
    level: i16,
}

/// Needs an admin, with at least the level of the member.
#[utoipa::path(patch, path = "/api/organizations/{organization}/members/{user}/",
    operation_id = "updateMember", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`"),
        ("user" = String, Path, description = "Uuid, or `@me`")),
    request_body = UpdateMember,
    responses((status = 200, body = Member), (status = "4XX", body = ErrorBody)))]
pub async fn update_member(
    Service(accounts): Service,
    Ids((id, user)): Ids<(String, String)>,
    headers: HeaderMap,
    Body(input): Body<UpdateMember>,
) -> Result<Json<Member>, ApiError> {
    let scope = Scope::write("organization_member");
    let access = accounts
        .organization(&headers, &id, scope, Level::Member)
        .await?;
    let caller = access.caller.user_id;
    let mut db = accounts.pool.begin().await?;
    let own = lock_members(&mut db, access.id, caller).await?;
    let (user, old) = find_member(&mut db, access.id, caller, &user).await?;
    if own < Level::Admin || old > own {
        return Err(ApiError::Forbidden);
    }
    let new = level_input(input.level, own)?;
    if old == Level::Owner && new < old {
        check_other_owner(&mut db, access.id, user).await?;
    }
    sqlx::query(
        "UPDATE organization_members SET level = $3 WHERE organization_id = $1 AND user_id = $2",
    )
    .bind(access.id)
    .bind(user)
    .bind(new as i16)
    .execute(&mut *db)
    .await?;
    trim_invites(&mut db, access.id, user, Some(new)).await?;
    let detail = json!({ "level": new as i16, "before": old as i16 });
    let kind = "OrganizationMembership";
    record(
        &mut db,
        entry(access.id, caller, kind, user, "updated", detail),
    )
    .await?;
    db.commit().await?;
    let member = members(&accounts.pool, access.id, Some(user)).await?.pop();
    member.map(Json).ok_or(ApiError::NotFound)
}

/// Removes a member, or leaves with `@me`. Access ends at once, also for the
/// user's API keys, and invites that they sent stop working.
#[utoipa::path(delete, path = "/api/organizations/{organization}/members/{user}/",
    operation_id = "removeMember", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`"),
        ("user" = String, Path, description = "Uuid, or `@me`")),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn remove_member(
    Service(accounts): Service,
    Ids((id, user)): Ids<(String, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let scope = Scope::write("organization_member");
    let access = accounts
        .organization(&headers, &id, scope, Level::Member)
        .await?;
    let caller = access.caller.user_id;
    let mut db = accounts.pool.begin().await?;
    let own = lock_members(&mut db, access.id, caller).await?;
    let (user, level) = find_member(&mut db, access.id, caller, &user).await?;
    if user != caller && (own < Level::Admin || level > own) {
        return Err(ApiError::Forbidden);
    }
    if level == Level::Owner {
        check_other_owner(&mut db, access.id, user).await?;
    }
    sqlx::query("DELETE FROM organization_members WHERE organization_id = $1 AND user_id = $2")
        .bind(access.id)
        .bind(user)
        .execute(&mut *db)
        .await?;
    trim_invites(&mut db, access.id, user, None).await?;
    sqlx::query(
        "UPDATE users SET last_organization_id = NULL, last_team_id = NULL
         WHERE id = $1 AND last_organization_id = $2",
    )
    .bind(user)
    .bind(access.id)
    .execute(&mut *db)
    .await?;
    let action = if user == caller { "left" } else { "removed" };
    let kind = "OrganizationMembership";
    record(
        &mut db,
        entry(access.id, caller, kind, user, action, json!({})),
    )
    .await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, ToSchema)]
pub struct ResetLink {
    /// For the admin to pass on. Null if it was sent by mail.
    link: Option<String>,
}

/// Lets a member set a new password. Sends a mail, or without a mail server
/// returns the link. Whoever has the link controls the account, so the caller
/// needs a session and, in every organisation of the member, to be an admin with
/// at least the member's level. Those who manage the instance need that only here.
#[utoipa::path(post, path = "/api/organizations/{organization}/members/{user}/password_reset/",
    operation_id = "resetMemberPassword", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`"),
        ("user" = String, Path, description = "Uuid")),
    responses((status = 200, body = ResetLink), (status = "4XX", body = ErrorBody)))]
pub async fn reset_member_password(
    Service(accounts): Service,
    Ids((id, user)): Ids<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<ResetLink>, ApiError> {
    let scope = Scope::write("organization_member");
    let access = accounts
        .organization(&headers, &id, scope, Level::Admin)
        .await?;
    let caller = &access.caller;
    if caller.key().is_some() {
        return Err(ApiError::Forbidden);
    }
    let mut db = accounts.pool.begin().await?;
    let (user, level) = find_member(&mut db, access.id, caller.user_id, &user).await?;
    let (email, is_instance_admin, elsewhere): (String, bool, bool) = sqlx::query_as(
        "SELECT u.email, u.is_instance_admin,
             EXISTS (SELECT 1 FROM organization_members theirs
                 LEFT JOIN organization_members own
                     ON own.organization_id = theirs.organization_id AND own.user_id = $2
                 WHERE theirs.user_id = u.id
                     AND (own.level IS NULL OR own.level < 8 OR own.level < theirs.level))
         FROM users u WHERE u.id = $1",
    )
    .bind(user)
    .bind(caller.user_id)
    .fetch_one(&mut *db)
    .await?;
    let allowed =
        level <= access.level && (caller.is_instance_admin || (!is_instance_admin && !elsewhere));
    if !allowed {
        return Err(ApiError::Forbidden);
    }
    accounts.limits.mail.check(caller.user_id)?;
    let kind = "OrganizationMembership";
    let action = "password_reset_requested";
    let entry = entry(access.id, caller.user_id, kind, user, action, json!({}));
    record(&mut db, entry).await?;
    db.commit().await?;
    if accounts.mailer.is_some() {
        accounts.mail_reset(user, email).await?;
        return Ok(Json(ResetLink { link: None }));
    }
    let token = accounts.create_reset(user, false).await?;
    let link = format!("{}/reset/{token}", accounts.site);
    Ok(Json(ResetLink { link: Some(link) }))
}

#[derive(Serialize, ToSchema)]
pub struct Invite {
    id: Uuid,
    target_email: String,
    /// 1 member, 8 admin, 15 owner.
    level: i16,
    created_by: Option<UserBasic>,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    is_expired: bool,
}

#[derive(Serialize, ToSchema)]
pub struct NewInvite {
    #[serde(flatten)]
    invite: Invite,
    /// A mail server has accepted the mail.
    emailing_attempt_made: bool,
    /// Only if no mail was sent on purpose, and only now. For the admin to pass on.
    invite_link: Option<String>,
}

#[derive(sqlx::FromRow)]
struct InviteRow {
    id: Uuid,
    email: String,
    level: i16,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    uuid: Option<Uuid>,
    creator_name: Option<String>,
    creator_email: Option<String>,
}

async fn invites(
    pool: &sqlx::PgPool,
    organization: Uuid,
    max: Level,
    id: Option<Uuid>,
) -> Result<Vec<Invite>, ApiError> {
    let rows: Vec<InviteRow> = sqlx::query_as(
        "SELECT i.id, i.email, i.level, i.created_at, i.expires_at,
             u.uuid, u.name AS creator_name, u.email AS creator_email
         FROM organization_invites i LEFT JOIN users u ON u.id = i.created_by
         WHERE i.organization_id = $1 AND i.level <= $2 AND ($3::uuid IS NULL OR i.id = $3)
         ORDER BY i.created_at DESC, i.id",
    )
    .bind(organization)
    .bind(max as i16)
    .bind(id)
    .fetch_all(pool)
    .await?;
    let invite = |row: InviteRow| Invite {
        id: row.id,
        target_email: row.email,
        level: row.level,
        created_by: match (row.uuid, row.creator_name, row.creator_email) {
            (Some(uuid), Some(name), Some(email)) => Some(UserBasic { uuid, name, email }),
            _ => None,
        },
        created_at: row.created_at,
        expires_at: row.expires_at,
        is_expired: row.expires_at <= Utc::now(),
    };
    Ok(rows.into_iter().map(invite).collect())
}

/// Needs an admin. Invites above the caller's level are left out.
#[utoipa::path(get, path = "/api/organizations/{organization}/invites/",
    operation_id = "listInvites", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`"), Paging),
    responses((status = 200, body = Page<Invite>), (status = "4XX", body = ErrorBody)))]
pub async fn list_invites(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Params(paging): Params<Paging>,
) -> Result<Json<Page<Invite>>, ApiError> {
    let scope = Scope::read("organization_member");
    let access = accounts
        .organization(&headers, &id, scope, Level::Admin)
        .await?;
    let all = invites(&accounts.pool, access.id, access.level, None).await?;
    let base = &accounts.site;
    let url = format!("{base}/api/organizations/{}/invites/", access.id);
    Ok(Page::new(all, &paging, &url))
}

const fn member() -> i16 {
    Level::Member as i16
}

const fn yes() -> bool {
    true
}

#[derive(Deserialize, ToSchema)]
pub struct CreateInvite {
    target_email: String,
    /// 1 member, 8 admin, 15 owner. Not above the caller's own. Default 1.
    #[serde(default = "member")]
    level: i16,
    /// Default true. With false the answer has the link.
    #[serde(default = "yes")]
    send_email: bool,
}

/// Needs an admin. Works for 3 days, and replaces an earlier invite for the same
/// address.
#[utoipa::path(post, path = "/api/organizations/{organization}/invites/",
    operation_id = "createInvite", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`")),
    request_body = CreateInvite,
    responses((status = 201, body = NewInvite), (status = "4XX", body = ErrorBody)))]
pub async fn create_invite(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<CreateInvite>,
) -> Result<(StatusCode, Json<NewInvite>), ApiError> {
    let scope = Scope::write("organization_member");
    let access = accounts
        .organization(&headers, &id, scope, Level::Admin)
        .await?;
    let caller = access.caller.user_id;
    let email = clean_email("target_email", &input.target_email)?;
    let mailer = accounts.mailer.as_ref().filter(|_| input.send_email);
    accounts.limits.mail.check(caller)?;

    let mut db = accounts.pool.begin().await?;
    let own = lock_members(&mut db, access.id, caller).await?;
    if own < Level::Admin {
        return Err(ApiError::Forbidden);
    }
    let level = level_input(input.level, own)?;
    let is_member: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM organization_members m JOIN users u ON u.id = m.user_id
             WHERE m.organization_id = $1 AND lower(u.email) = lower($2))",
    )
    .bind(access.id)
    .bind(&email)
    .fetch_one(&mut *db)
    .await?;
    if is_member {
        return Err(ApiError::Invalid {
            code: "existing_member",
            detail: "This person is already a member.".into(),
            attr: Some("target_email".into()),
        });
    }
    sqlx::query(
        "DELETE FROM organization_invites
         WHERE organization_id = $1 AND lower(email) = lower($2) AND level <= $3",
    )
    .bind(access.id)
    .bind(&email)
    .bind(own as i16)
    .execute(&mut *db)
    .await?;
    let token = random_token(if mailer.is_some() { MAILED } else { "l" });
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO organization_invites
             (organization_id, email, level, token_hash, created_by, expires_at)
         VALUES ($1, $2, $3, $4, $5, now() + make_interval(days => $6)) RETURNING id",
    )
    .bind(access.id)
    .bind(&email)
    .bind(level as i16)
    .bind(sha256(&token))
    .bind(caller)
    .bind(INVITE_DAYS)
    .fetch_one(&mut *db)
    .await?;
    let detail = json!({ "level": level as i16 });
    record(
        &mut db,
        entry(
            access.id,
            caller,
            "OrganizationInvite",
            id,
            "created",
            detail,
        ),
    )
    .await?;
    let organization: String = sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
        .bind(access.id)
        .fetch_one(&mut *db)
        .await?;
    db.commit().await?;

    let link = format!("{}/signup/{token}", accounts.site);
    let mut sent = false;
    if let Some(mailer) = mailer {
        let mail = Mail {
            to: email,
            subject: format!("Invitation to {organization}"),
            text: format!(
                "You are invited to join {organization}. Open this link to accept:\n\n{link}\n\n\
                 It works once, within {INVITE_DAYS} days.\n"
            ),
        };
        match mailer.send(mail).await {
            Ok(()) => sent = true,
            Err(error) => tracing::error!(%error, "an invite was not sent"),
        }
    }
    let invite = invites(&accounts.pool, access.id, own, Some(id)).await?;
    let invite = invite.into_iter().next().ok_or(ApiError::NotFound)?;
    let new = NewInvite {
        invite,
        emailing_attempt_made: sent,
        invite_link: mailer.is_none().then_some(link),
    };
    Ok((StatusCode::CREATED, Json(new)))
}

/// Needs an admin. An invite above the caller's level is not found.
#[utoipa::path(delete, path = "/api/organizations/{organization}/invites/{invite}/",
    operation_id = "deleteInvite", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`"),
        ("invite" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn delete_invite(
    Service(accounts): Service,
    Ids((id, invite)): Ids<(String, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let scope = Scope::write("organization_member");
    let access = accounts
        .organization(&headers, &id, scope, Level::Admin)
        .await?;
    let mut db = accounts.pool.begin().await?;
    let deleted = sqlx::query(
        "DELETE FROM organization_invites
         WHERE id = $1 AND organization_id = $2 AND level <= $3",
    )
    .bind(invite)
    .bind(access.id)
    .bind(access.level as i16)
    .execute(&mut *db)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let (user, kind) = (access.caller.user_id, "OrganizationInvite");
    record(
        &mut db,
        entry(access.id, user, kind, invite, "deleted", json!({})),
    )
    .await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("  My Ünit & Co. "), "my-nit-co");
        assert_eq!(slug("🦔"), "organization");
        assert_eq!(slug(&"a".repeat(100)).len(), 48);
    }
}
