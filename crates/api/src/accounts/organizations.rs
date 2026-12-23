//! Organisations, their members and invites.

use app_core::auth::{Level, Scope};
use app_core::error::{ApiError, ErrorBody};
use app_deletion::What;
use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use super::Accounts;
use super::access::{Caller, Which, level};
use super::activity::record_in_organization;
use super::change::Hold;
use super::crypto::{random_token, sha256};
use super::http::{Body, Ids, OptionalBody, Page, Paging, Params, Service};
use super::login::{
    LinkData, MAILED, PASSWORD_RESET, clean_email, clean_name, create_link, level_input,
};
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

#[derive(Serialize, ToSchema, sqlx::FromRow)]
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
    #[sqlx(skip)]
    projects: Vec<Project>,
    /// The environments of `projects`.
    #[sqlx(skip)]
    teams: Vec<EnvironmentBasic>,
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
             WHERE m.user_id = $1 AND o.deletion_requested_at IS NULL
             ORDER BY o.name, o.id",
        )
        .bind(caller.user_id)
        .fetch_all(&self.pool)
        .await?;
        all.retain(|organization| caller.sees_organization(organization.id));
        Ok(all)
    }

    /// `None` if the caller is no member, or lacks a second factor that the
    /// organisation requires.
    pub async fn organization_details(
        &self,
        caller: &Caller,
        id: Uuid,
    ) -> Result<Option<Organization>, ApiError> {
        if !caller.sees_organization(id) {
            return Ok(None);
        }
        let found: Option<Organization> = sqlx::query_as(
            "SELECT o.id, o.name, o.slug, o.created_at, o.enforce_2fa,
                 m.level AS membership_level,
                 (SELECT count(*) FROM organization_members
                  WHERE organization_id = o.id) AS member_count
             FROM organizations o
             JOIN organization_members m ON m.organization_id = o.id AND m.user_id = $2
             WHERE o.id = $1 AND ($3 OR NOT o.enforce_2fa)
                 AND o.deletion_requested_at IS NULL",
        )
        .bind(id)
        .bind(caller.user_id)
        .bind(caller.has_2fa)
        .fetch_optional(&self.pool)
        .await?;
        let Some(mut organization) = found else {
            return Ok(None);
        };
        let which = Which {
            organization: Some(id),
            ..Which::default()
        };
        organization.projects = self.visible_projects(caller, which).await?;
        let projects = organization.projects.iter();
        let teams = projects.flat_map(|project| &project.environments);
        organization.teams = teams.cloned().collect();
        Ok(Some(organization))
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
    record_in_organization(db, id, user_id, "Organization", id, "created", json!({})).await?;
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
    let mut caller = accounts.signed_in(&headers, true).await?;
    if !caller.is_instance_admin {
        return Err(ApiError::Forbidden);
    }
    let name = clean_name("name", &input.name)?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    if !caller.is_instance_admin {
        return Err(ApiError::Forbidden);
    }
    let id = insert_organization(&mut own.db, caller.user_id, &name).await?;
    own.db.commit().await?;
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

/// Needs an admin, and a session to change `enforce_2fa`.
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
    if input.enforce_2fa.is_some() {
        access.caller.needs_session()?;
    }
    let changes = json!({ "name": name.is_some(), "enforce_2fa": input.enforce_2fa });
    let (mut db, access) = accounts.change_organization(access, Hold::Changed).await?;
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
    let (id, kind) = (access.id, "Organization");
    record_in_organization(&mut db, id, user, kind, id, "updated", changes).await?;
    db.commit().await?;
    let organization = accounts.organization_details(&access.caller, access.id);
    organization.await?.map(Json).ok_or(ApiError::NotFound)
}

/// Deletes the organisation with its projects, settings and tokens. Needs an
/// owner with a session. All of it is gone at once, and its data is deleted after a day,
/// in which an instance admin can bring it back.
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
    access.caller.needs_session()?;
    let (mut db, access) = accounts.change_organization(access, Hold::Deleted).await?;
    let teams = accounts
        .team_tokens(&mut *db, None, Some(access.id))
        .await?;
    let (id, user) = (access.id, access.caller.user_id);
    app_deletion::request(&mut db, What::Organization(id), Some(user)).await?;
    record_in_organization(&mut db, id, user, "Organization", id, "deleted", json!({})).await?;
    db.commit().await?;
    accounts.forget_teams(&teams).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct UserBasic {
    pub uuid: Uuid,
    pub name: String,
    pub email: String,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Member {
    id: Uuid,
    /// Number of the user, which assignees have.
    user_id: i64,
    #[sqlx(flatten)]
    user: UserBasic,
    /// 1 member, 8 admin, 15 owner.
    level: i16,
    joined_at: DateTime<Utc>,
    is_2fa_enabled: bool,
}

async fn members(
    pool: &sqlx::PgPool,
    organization: Uuid,
    user: Option<i64>,
) -> Result<Vec<Member>, sqlx::Error> {
    sqlx::query_as(
        "SELECT m.id, m.user_id, u.uuid, u.name, u.email, m.level, m.joined_at,
             EXISTS (SELECT 1 FROM totp_devices d
                 WHERE d.user_id = u.id AND d.confirmed_at IS NOT NULL) AS is_2fa_enabled
         FROM organization_members m JOIN users u ON u.id = m.user_id
         WHERE m.organization_id = $1 AND u.is_active AND ($2::bigint IS NULL OR u.id = $2)
         ORDER BY m.joined_at DESC, m.id",
    )
    .bind(organization)
    .bind(user)
    .fetch_all(pool)
    .await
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

pub async fn member_level(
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

/// Fails if no other active owner is left. Only safe while the organisation
/// is held as `Hold::Changed`.
pub async fn check_other_owner(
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
pub async fn trim_invites(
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

pub async fn end_membership(
    db: &mut PgConnection,
    organization: Uuid,
    user: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM organization_members WHERE organization_id = $1 AND user_id = $2")
        .bind(organization)
        .bind(user)
        .execute(&mut *db)
        .await?;
    trim_invites(db, organization, user, None).await?;
    sqlx::query(
        "UPDATE users SET last_organization_id = NULL, last_team_id = NULL
         WHERE id = $1 AND last_organization_id = $2",
    )
    .bind(user)
    .bind(organization)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Deserialize, ToSchema)]
pub struct UpdateMember {
    /// 1 member, 8 admin, 15 owner. Not above the caller's own.
    level: i16,
}

/// Needs an admin, with at least the level of the member. A key can only lower the
/// level.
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
    let (mut db, access) = accounts.change_organization(access, Hold::Changed).await?;
    let (caller, own) = (access.caller.user_id, access.level);
    let (user, old) = find_member(&mut db, access.id, caller, &user).await?;
    if own < Level::Admin || old > own {
        return Err(ApiError::Forbidden);
    }
    let new = level_input(input.level, own)?;
    // A key that was stolen must not lead to more rights that stay without it.
    if new > old && access.caller.key().is_some() {
        return Err(ApiError::Forbidden);
    }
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
    record_in_organization(&mut db, access.id, caller, kind, user, "updated", detail).await?;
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
    let (mut db, access) = accounts.change_organization(access, Hold::Changed).await?;
    let (caller, own) = (access.caller.user_id, access.level);
    let (user, level) = find_member(&mut db, access.id, caller, &user).await?;
    if user != caller && (own < Level::Admin || level > own) {
        return Err(ApiError::Forbidden);
    }
    if level == Level::Owner {
        check_other_owner(&mut db, access.id, user).await?;
    }
    end_membership(&mut db, access.id, user).await?;
    let action = if user == caller { "left" } else { "removed" };
    let kind = "OrganizationMembership";
    record_in_organization(&mut db, access.id, caller, kind, user, action, json!({})).await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether `admin` may give `user`, another member, a new password. Never to
/// themselves: whoever stole a session would get the account without the password. Whoever does
/// that controls the account, so it takes an admin with at least the member's level
/// in every organisation of the member. That also goes for those who manage the
/// instance: they have no access to the data of other organisations.
pub async fn may_reset(
    db: &mut PgConnection,
    organization: Uuid,
    admin: i64,
    user: i64,
) -> Result<bool, sqlx::Error> {
    let allowed: Option<bool> = sqlx::query_scalar(
        "SELECT a.is_active AND a.id <> u.id AND own.level >= 8 AND own.level >= theirs.level
             AND (a.is_instance_admin OR NOT u.is_instance_admin) AND NOT EXISTS (
                 SELECT 1 FROM organization_members t
                 LEFT JOIN organization_members o
                     ON o.organization_id = t.organization_id AND o.user_id = a.id
                 WHERE t.user_id = u.id
                     AND (o.level IS NULL OR o.level < 8 OR o.level < t.level))
         FROM organization_members own
         JOIN organization_members theirs ON theirs.organization_id = own.organization_id
         JOIN users a ON a.id = own.user_id
         JOIN users u ON u.id = theirs.user_id
         WHERE own.organization_id = $1 AND own.user_id = $2 AND theirs.user_id = $3",
    )
    .bind(organization)
    .bind(admin)
    .bind(user)
    .fetch_optional(db)
    .await?;
    Ok(allowed.unwrap_or(false))
}

#[derive(Serialize, ToSchema)]
pub struct ResetLink {
    /// For the admin to pass on. Null if it was sent by mail.
    link: Option<String>,
}

#[derive(Default, Deserialize, ToSchema)]
pub struct ResetOptions {
    /// For someone who lost their device and the backup codes.
    #[serde(default)]
    remove_second_factor: bool,
    /// For an account that someone else may have used.
    #[serde(default)]
    remove_api_keys: bool,
}

/// Lets a member set a new password. Sends a mail, or without a mail server
/// returns the link. Whoever has the link controls the account, so the caller
/// needs a session and, in every organisation of the member, to be an admin with
/// at least the member's level. The link stops working when the caller loses these
/// rights. Without the options the second factor and the API keys stay.
#[utoipa::path(post, path = "/api/organizations/{organization}/members/{user}/password_reset/",
    operation_id = "resetMemberPassword", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`"),
        ("user" = String, Path, description = "Uuid")),
    request_body = Option<ResetOptions>,
    responses((status = 200, body = ResetLink), (status = "4XX", body = ErrorBody)))]
pub async fn reset_member_password(
    Service(accounts): Service,
    Ids((id, user)): Ids<(String, String)>,
    headers: HeaderMap,
    OptionalBody(options): OptionalBody<ResetOptions>,
) -> Result<Json<ResetLink>, ApiError> {
    let scope = Scope::write("organization_member");
    let access = accounts
        .organization(&headers, &id, scope, Level::Admin)
        .await?;
    access.caller.needs_session()?;
    let (mut db, access) = accounts.change_organization(access, Hold::Shared).await?;
    let admin = access.caller.user_id;
    let (user, _) = find_member(&mut db, access.id, admin, &user).await?;
    if !may_reset(&mut db, access.id, admin, user).await? {
        return Err(ApiError::Forbidden);
    }
    accounts.limits.mail.check(admin)?;
    let email = sqlx::query_scalar("SELECT email FROM users WHERE id = $1");
    let email: String = email.bind(user).fetch_one(&mut *db).await?;
    let link = LinkData {
        mailed: accounts.mailer.is_some(),
        by_operator: false,
        by: Some(admin),
        organization: Some(access.id),
        remove_second_factor: options.remove_second_factor,
        remove_api_keys: options.remove_api_keys,
    };
    let token = create_link(&mut *db, user, PASSWORD_RESET, &link).await?;
    let kind = "OrganizationMembership";
    let action = "password_reset_requested";
    let detail = json!({
        "remove_second_factor": options.remove_second_factor,
        "remove_api_keys": options.remove_api_keys,
    });
    record_in_organization(&mut db, access.id, admin, kind, user, action, detail).await?;
    db.commit().await?;
    if accounts.mailer.is_some() {
        accounts.mail_reset(email, &token).await?;
        return Ok(Json(ResetLink { link: None }));
    }
    let link = format!("{}/reset/{token}", accounts.site);
    Ok(Json(ResetLink { link: Some(link) }))
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Invite {
    id: Uuid,
    #[sqlx(rename = "email")]
    target_email: String,
    /// 1 member, 8 admin, 15 owner.
    level: i16,
    #[sqlx(json(nullable))]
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

async fn invites(
    pool: &sqlx::PgPool,
    organization: Uuid,
    max: Level,
    id: Option<Uuid>,
) -> Result<Vec<Invite>, sqlx::Error> {
    sqlx::query_as(
        "SELECT i.id, i.email, i.level, i.created_at, i.expires_at,
             i.expires_at <= now() AS is_expired,
             CASE WHEN u.id IS NOT NULL THEN jsonb_build_object(
                 'uuid', u.uuid, 'name', u.name, 'email', u.email) END AS created_by
         FROM organization_invites i LEFT JOIN users u ON u.id = i.created_by
         WHERE i.organization_id = $1 AND i.level <= $2 AND ($3::uuid IS NULL OR i.id = $3)
         ORDER BY i.created_at DESC, i.id",
    )
    .bind(organization)
    .bind(max as i16)
    .bind(id)
    .fetch_all(pool)
    .await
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
/// address. Needs a session.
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
    access.caller.needs_session()?;
    let email = clean_email("target_email", &input.target_email)?;
    let mailer = accounts.mailer.as_ref().filter(|_| input.send_email);
    accounts.limits.mail.check(access.caller.user_id)?;

    let (mut db, access) = accounts.change_organization(access, Hold::Changed).await?;
    let (caller, own) = (access.caller.user_id, access.level);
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
    let kind = "OrganizationInvite";
    record_in_organization(&mut db, access.id, caller, kind, id, "created", detail).await?;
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
            html: None,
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
    let (mut db, access) = accounts.change_organization(access, Hold::Changed).await?;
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
    let detail = json!({});
    record_in_organization(&mut db, access.id, user, kind, invite, "deleted", detail).await?;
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
