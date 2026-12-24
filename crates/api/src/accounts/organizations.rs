//! Organisations, their members and invites.

use app_core::activity::changes;
use app_core::auth::{Level, Scope};
use app_core::error::{ApiError, ErrorBody};
use app_deletion::What;
use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgExecutor, Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use super::Accounts;
use super::access::{Caller, OrganizationAccess, Which, level, rules_of};
use super::activity::record_in_organization;
use super::change::Hold;
use super::crypto::{random_token, sha256};
use super::http::{Body, Ids, OptionalBody, Page, Paging, Params, Service, nullable};
use super::login::{
    LinkData, MAILED, PASSWORD_RESET, clean_email, clean_name, create_link, level_input,
};
use super::mail::Mail;
use super::projects::{EnvironmentBasic, Project, insert_project};

/// As in PostHog.
const INVITE_DAYS: i32 = 3;
const MAX_DOMAINS: usize = 50;
/// As in PostHog.
const MAX_INVITES: usize = 20;
const MAX_MESSAGE: usize = 1000;

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct OrganizationBasic {
    pub id: Uuid,
    name: String,
    slug: String,
    /// 1 member, 8 admin, 15 owner.
    membership_level: i16,
    /// Counts up with each new logo. Null without one.
    picture: Option<i32>,
}

/// Above each page, for all members.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct MemberNotice {
    message: String,
    #[serde(default)]
    action: Option<NoticeAction>,
}

/// A button.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct NoticeAction {
    label: String,
    url: String,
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
    /// Without it only admins can.
    members_can_create_projects: bool,
    /// As members, and they only see their own invites. Without it only admins can.
    members_can_invite: bool,
    /// Without it only those of admins work here. Flags for server SDKs work with any.
    members_can_use_personal_api_keys: bool,
    /// Without it members see themselves, and those who are listed in the same project.
    members_can_see_org_members: bool,
    /// Without it no link works for people without an account. Pages of surveys do.
    allow_publicly_shared_resources: bool,
    /// New projects and environments do not keep the addresses of clients.
    default_anonymize_ips: bool,
    /// Only people with an address of these domains get in. Empty: everybody can. With a mail
    /// server, invites then only go out by mail. Without one nobody proves an address.
    allowed_domains: Vec<String>,
    /// Counts up with each new logo. Null without one.
    picture: Option<i32>,
    #[sqlx(json(nullable))]
    member_notice: Option<MemberNotice>,
    member_count: i64,
    /// Those that the caller can see.
    #[sqlx(skip)]
    projects: Vec<Project>,
    /// The environments of `projects`.
    #[sqlx(skip)]
    teams: Vec<EnvironmentBasic>,
}

impl Accounts {
    /// Whoever may sign up gets an organisation in the same way.
    pub fn may_create_organizations(&self, caller: &Caller) -> Result<(), ApiError> {
        if caller.is_instance_admin || self.signup_enabled {
            return Ok(());
        }
        Err(ApiError::Refused(
            "Only those who manage this server can create organizations.",
        ))
    }

    /// All organisations of the caller that the credential may reach.
    pub async fn organizations_of(
        &self,
        caller: &Caller,
    ) -> Result<Vec<OrganizationBasic>, ApiError> {
        let mut all: Vec<OrganizationBasic> = sqlx::query_as(
            "SELECT o.id, o.name, o.slug, o.picture, m.level AS membership_level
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

    /// `None` if the caller is no member, or the rules of the organisation keep them out.
    pub async fn organization_details(
        &self,
        caller: &Caller,
        id: Uuid,
    ) -> Result<Option<Organization>, ApiError> {
        if !caller.sees_organization(id) {
            return Ok(None);
        }
        let rules = rules_of(&self.pool, caller, id).await?;
        if rules.is_none_or(|(level, rules)| rules.check(caller, level).is_err()) {
            return Ok(None);
        }
        let found: Option<Organization> = sqlx::query_as(
            "SELECT o.id, o.name, o.slug, o.created_at, o.enforce_2fa,
                 o.members_can_create_projects, o.members_can_invite,
                 o.members_can_use_personal_api_keys, o.members_can_see_org_members,
                 o.allow_publicly_shared_resources, o.default_anonymize_ips,
                 coalesce(o.allowed_domains, '{}') AS allowed_domains,
                 m.level AS membership_level, o.picture, o.member_notice,
                 (SELECT count(*) FROM organization_members
                  WHERE organization_id = o.id) AS member_count
             FROM organizations o
             JOIN organization_members m ON m.organization_id = o.id AND m.user_id = $2
             WHERE o.id = $1 AND o.deletion_requested_at IS NULL",
        )
        .bind(id)
        .bind(caller.user_id)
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
    /// Default: `Default project`.
    project_name: Option<String>,
}

/// With its first project. The caller becomes the owner. Needs a session of someone who
/// manages the instance, or a server where everyone may sign up.
#[utoipa::path(post, path = "/api/organizations/", operation_id = "createOrganization",
    tag = "organizations", request_body = CreateOrganization,
    responses((status = 201, body = Organization), (status = "4XX", body = ErrorBody)))]
pub async fn create(
    Service(accounts): Service,
    headers: HeaderMap,
    Body(input): Body<CreateOrganization>,
) -> Result<(StatusCode, Json<Organization>), ApiError> {
    let mut caller = accounts.signed_in(&headers, true).await?;
    accounts.may_create_organizations(&caller)?;
    let name = clean_name("name", &input.name)?;
    let project = input.project_name.as_deref().unwrap_or("Default project");
    let project = clean_name("project_name", project)?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    accounts.may_create_organizations(&caller)?;
    let user = caller.user_id;
    let id = insert_organization(&mut own.db, user, &name).await?;
    let (team, token) = insert_project(&mut own.db, user, id, &project, false).await?;
    own.db.commit().await?;
    accounts.directory.forget(team, &[&token]).await;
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
    members_can_create_projects: Option<bool>,
    /// Turning it off also deletes the open invites of members.
    members_can_invite: Option<bool>,
    members_can_use_personal_api_keys: Option<bool>,
    members_can_see_org_members: Option<bool>,
    allow_publicly_shared_resources: Option<bool>,
    /// Changes nothing for environments that exist.
    default_anonymize_ips: Option<bool>,
    /// Such as `example.com`, which does not include `mail.example.com`. Has to include that
    /// of the caller. Empty: everybody can get in.
    allowed_domains: Option<Vec<String>>,
    /// Null removes it.
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<MemberNotice>)]
    member_notice: Option<Option<MemberNotice>>,
}

fn clean_notice(notice: MemberNotice) -> Result<MemberNotice, ApiError> {
    let invalid = |detail: &str| ApiError::invalid("member_notice", detail);
    let is_bad = |text: &str| text.chars().any(|c| c.is_control() && c != '\n');
    let message = notice.message.trim().to_owned();
    if message.is_empty() || message.chars().count() > MAX_MESSAGE || is_bad(&message) {
        return Err(invalid("Write a message of at most 1,000 characters."));
    }
    let action = notice.action.map(|action| {
        let label = action.label.trim().to_owned();
        let url = action.url.trim().to_owned();
        if label.is_empty() || label.chars().count() > 40 || is_bad(&label) {
            return Err(invalid("The button needs a text of at most 40 characters."));
        }
        // Anything else, such as `javascript:`, would run for each member.
        let lower = url.to_ascii_lowercase();
        let is_web = lower.starts_with("https://") || lower.starts_with("http://");
        if !is_web || url.len() > 2000 || url.chars().any(|c| c.is_control() || c == ' ') {
            return Err(invalid("The link must start with http:// or https://."));
        }
        Ok(NoticeAction { label, url })
    });
    let action = action.transpose()?;
    Ok(MemberNotice { message, action })
}

/// Old and new values for the activity log.
async fn settings_of(db: &mut PgConnection, id: Uuid) -> Result<Value, sqlx::Error> {
    let query = "SELECT to_jsonb(o) FROM organizations o WHERE id = $1";
    sqlx::query_scalar(query).bind(id).fetch_one(db).await
}

const LOGGED: [&str; 11] = [
    "name",
    "enforce_2fa",
    "members_can_create_projects",
    "members_can_invite",
    "members_can_use_personal_api_keys",
    "members_can_see_org_members",
    "allow_publicly_shared_resources",
    "default_anonymize_ips",
    "allowed_domains",
    "member_notice",
    "slug",
];

/// Lower case, sorted, and each one once.
fn clean_domains(domains: Vec<String>) -> Result<Vec<String>, ApiError> {
    let invalid = |detail: String| Err(ApiError::invalid("allowed_domains", detail));
    if domains.len() > MAX_DOMAINS {
        return invalid(format!("Use at most {MAX_DOMAINS} domains."));
    }
    let mut clean = Vec::new();
    for domain in domains {
        let domain = domain.trim().to_lowercase();
        let domain = domain.strip_prefix('@').unwrap_or(&domain);
        let is_label = |label: &str| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_alphanumeric() || c == '-')
        };
        if domain.len() > 253 || !domain.contains('.') || !domain.split('.').all(is_label) {
            return invalid("Write each domain like example.com.".into());
        }
        clean.push(domain.to_owned());
    }
    clean.sort();
    clean.dedup();
    Ok(clean)
}

/// Needs an admin, and a session to change anything but the name.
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
    let domains = input.allowed_domains.map(clean_domains).transpose()?;
    let notice = input.member_notice;
    let notice = notice.map(|notice| notice.map(clean_notice).transpose());
    let notice = notice.transpose()?;
    let settings = json!({
        "enforce_2fa": input.enforce_2fa,
        "members_can_create_projects": input.members_can_create_projects,
        "members_can_invite": input.members_can_invite,
        "members_can_use_personal_api_keys": input.members_can_use_personal_api_keys,
        "members_can_see_org_members": input.members_can_see_org_members,
        "allow_publicly_shared_resources": input.allow_publicly_shared_resources,
        "default_anonymize_ips": input.default_anonymize_ips,
        "allowed_domains": domains,
    });
    let is_sent = |settings: &Value| {
        let all = settings.as_object();
        all.is_some_and(|all| all.values().any(|value| !value.is_null()))
    };
    if is_sent(&settings) || notice.is_some() {
        access.caller.needs_session()?;
    }
    let (mut db, access) = accounts.change_organization(access, Hold::Changed).await?;
    let user = access.caller.user_id;
    if let Some(domains) = domains.as_ref().filter(|domains| !domains.is_empty()) {
        // Whoever sets it must not lock themselves out: nobody else may be left inside.
        let own = "SELECT address_allowed(email, $2) FROM users WHERE id = $1";
        let own = sqlx::query_scalar(own).bind(user).bind(domains);
        let own: bool = own.fetch_one(&mut *db).await?;
        if !own {
            let detail = "Add the domain of your own e-mail address, or you lose access.";
            return Err(ApiError::invalid("allowed_domains", detail));
        }
    }
    let before = settings_of(&mut db, access.id).await?;
    sqlx::query(
        "UPDATE organizations SET name = coalesce($2, name),
             enforce_2fa = coalesce($3, enforce_2fa),
             members_can_create_projects = coalesce($4, members_can_create_projects),
             members_can_invite = coalesce($5, members_can_invite),
             members_can_use_personal_api_keys =
                 coalesce($6, members_can_use_personal_api_keys),
             members_can_see_org_members = coalesce($7, members_can_see_org_members),
             allow_publicly_shared_resources = coalesce($8, allow_publicly_shared_resources),
             allowed_domains = CASE WHEN $9::text[] IS NULL THEN allowed_domains
                 ELSE nullif($9, '{}') END,
             default_anonymize_ips = coalesce($10, default_anonymize_ips),
             member_notice = CASE WHEN $11 THEN $12 ELSE member_notice END
         WHERE id = $1",
    )
    .bind(access.id)
    .bind(name)
    .bind(input.enforce_2fa)
    .bind(input.members_can_create_projects)
    .bind(input.members_can_invite)
    .bind(input.members_can_use_personal_api_keys)
    .bind(input.members_can_see_org_members)
    .bind(input.allow_publicly_shared_resources)
    .bind(domains)
    .bind(input.default_anonymize_ips)
    .bind(notice.is_some())
    .bind(notice.flatten().map(|notice| json!(notice)))
    .execute(&mut *db)
    .await?;
    if input.members_can_invite == Some(false) {
        sqlx::query(
            "DELETE FROM organization_invites i USING organization_members m
             WHERE i.organization_id = $1 AND m.organization_id = $1
                 AND m.user_id = i.created_by AND m.level < 8",
        )
        .bind(access.id)
        .execute(&mut *db)
        .await?;
    }
    let (id, kind) = (access.id, "Organization");
    let after = settings_of(&mut db, id).await?;
    let changed = changes(&before, &after, &LOGGED);
    if !changed.is_empty() {
        let detail = json!({ "name": after["name"], "changes": changed });
        record_in_organization(&mut db, id, user, kind, id, "updated", detail).await?;
    }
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
    /// Counts up with each new picture. Null without one.
    #[serde(default)]
    pub picture: Option<i32>,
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
    /// Null if they have not signed in since the server keeps it.
    last_login_at: Option<DateTime<Utc>>,
    is_email_verified: bool,
}

/// For `seen_by` only those whom that member can see if members cannot see each other:
/// themselves, and who is listed in a project together with them.
async fn members(
    pool: &sqlx::PgPool,
    organization: Uuid,
    user: Option<i64>,
    seen_by: Option<i64>,
) -> Result<Vec<Member>, sqlx::Error> {
    sqlx::query_as(
        "SELECT m.id, m.user_id, u.uuid, u.name, u.email, u.picture, m.level, m.joined_at,
             u.last_login_at, u.email_verified_at IS NOT NULL AS is_email_verified,
             EXISTS (SELECT 1 FROM totp_devices d
                 WHERE d.user_id = u.id AND d.confirmed_at IS NOT NULL) AS is_2fa_enabled
         FROM organization_members m JOIN users u ON u.id = m.user_id
         WHERE m.organization_id = $1 AND u.is_active AND ($2::bigint IS NULL OR u.id = $2)
             AND ($3::bigint IS NULL OR u.id = $3
                 OR (SELECT members_can_see_org_members FROM organizations WHERE id = $1)
                 OR EXISTS (SELECT 1 FROM project_members own
                     JOIN project_members theirs ON theirs.project_id = own.project_id
                     WHERE own.organization_id = $1 AND own.user_id = $3
                         AND theirs.user_id = u.id))
         ORDER BY m.joined_at DESC, m.id",
    )
    .bind(organization)
    .bind(user)
    .bind(seen_by)
    .fetch_all(pool)
    .await
}

/// Every member can see the others, unless `members_can_see_org_members` is off.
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
    let seen_by = (access.level < Level::Admin).then_some(access.caller.user_id);
    let all = members(&accounts.pool, access.id, None, seen_by).await?;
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
pub async fn find_member(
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
    sqlx::query(
        "DELETE FROM organization_invites
         WHERE organization_id = $1 AND created_by = $2 AND level > CASE WHEN $3 >= 8
             OR (SELECT members_can_invite FROM organizations WHERE id = $1) THEN $3 ELSE 0 END",
    )
    .bind(organization)
    .bind(user)
    .bind(now.map_or(0, |level| level as i16))
    .execute(db)
    .await?;
    Ok(())
}

/// For the activity log. Empty if there is only an address, which does not belong there.
pub async fn person_name(db: &mut PgConnection, user: i64) -> Result<String, sqlx::Error> {
    let name = "SELECT name FROM users WHERE id = $1";
    sqlx::query_scalar(name).bind(user).fetch_one(db).await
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
    let changed = json!({ "field": "level", "before": old as i16, "after": new as i16 });
    let name = person_name(&mut db, user).await?;
    let detail = json!({ "name": name, "changes": [changed] });
    let kind = "OrganizationMembership";
    record_in_organization(&mut db, access.id, caller, kind, user, "updated", detail).await?;
    db.commit().await?;
    let member = members(&accounts.pool, access.id, Some(user), None)
        .await?
        .pop();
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
    let detail = json!({ "name": person_name(&mut db, user).await? });
    end_membership(&mut db, access.id, user).await?;
    let action = if user == caller { "left" } else { "removed" };
    let kind = "OrganizationMembership";
    record_in_organization(&mut db, access.id, caller, kind, user, action, detail).await?;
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

/// A project that the person is added to when they accept.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct InviteProject {
    id: i64,
    /// May change the project and its members.
    #[serde(default)]
    is_admin: bool,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Invite {
    id: Uuid,
    #[sqlx(rename = "email")]
    target_email: String,
    /// Of the person. Empty if nobody has given it.
    name: String,
    /// 1 member, 8 admin, 15 owner.
    level: i16,
    #[sqlx(json(nullable))]
    created_by: Option<UserBasic>,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    is_expired: bool,
    #[sqlx(json)]
    projects: Vec<InviteProject>,
    /// To be passed on. Null if it went out by mail: who has that link has shown that the
    /// address is theirs, so nobody else gets to see it. Only for a session.
    #[sqlx(skip)]
    invite_link: Option<String>,
    #[serde(skip)]
    sealed_token: Option<Vec<u8>>,
}

#[derive(Serialize, ToSchema)]
pub struct NewInvite {
    #[serde(flatten)]
    invite: Invite,
    /// A mail server has accepted the mail.
    emailing_attempt_made: bool,
}

fn invite_purpose(id: Uuid) -> String {
    format!("invite:{id}")
}

impl Accounts {
    /// `shown`: with the links that may be passed on.
    async fn invites(
        &self,
        access: &OrganizationAccess,
        ids: Option<&[Uuid]>,
        by: Option<i64>,
        shown: bool,
    ) -> Result<Vec<Invite>, ApiError> {
        let mut all: Vec<Invite> = sqlx::query_as(
            "SELECT i.id, i.email, i.name, i.level, i.created_at, i.expires_at, i.sealed_token,
                 i.expires_at <= now() AS is_expired,
                 CASE WHEN u.id IS NOT NULL THEN jsonb_build_object(
                     'uuid', u.uuid, 'name', u.name, 'email', u.email,
                     'picture', u.picture) END AS created_by,
                 coalesce((SELECT jsonb_agg(jsonb_build_object('id', p.project_id,
                         'is_admin', p.is_admin) ORDER BY p.project_id)
                     FROM organization_invite_projects p WHERE p.invite_id = i.id), '[]')
                     AS projects
             FROM organization_invites i LEFT JOIN users u ON u.id = i.created_by
             WHERE i.organization_id = $1 AND i.level <= $2
                 AND ($3::uuid[] IS NULL OR i.id = ANY($3))
                 AND ($4::bigint IS NULL OR i.created_by = $4)
             ORDER BY i.created_at DESC, i.id",
        )
        .bind(access.id)
        .bind(access.level as i16)
        .bind(ids)
        .bind(by)
        .fetch_all(&self.pool)
        .await?;
        for invite in all.iter_mut().filter(|_| shown) {
            let Some(sealed) = invite.sealed_token.take().filter(|_| !invite.is_expired) else {
                continue;
            };
            // One from before another key of the server cannot be read, and is just not shown.
            let token = self.secrets.open(&invite_purpose(invite.id), &sealed).ok();
            let token = token.and_then(|token| String::from_utf8(token).ok());
            invite.invite_link = token.map(|token| format!("{}/signup/{token}", self.site));
        }
        Ok(all)
    }
}

/// Members can only invite, and look after what they sent, if the organisation allows it.
/// The user whose invites they are limited to: `None` for an admin.
async fn may_invite(
    db: impl PgExecutor<'_>,
    access: &OrganizationAccess,
) -> Result<Option<i64>, ApiError> {
    if access.level >= Level::Admin {
        return Ok(None);
    }
    let allowed = "SELECT members_can_invite FROM organizations WHERE id = $1";
    let allowed = sqlx::query_scalar(allowed).bind(access.id);
    let allowed: bool = allowed.fetch_one(db).await?;
    if !allowed {
        return Err(ApiError::Refused(
            "Only administrators can invite people to this organization. An administrator can \
             allow it to members in the settings of the organization.",
        ));
    }
    Ok(Some(access.caller.user_id))
}

/// Needs an admin, or `members_can_invite`: then only one's own. Invites above the
/// caller's level are left out.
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
        .organization(&headers, &id, scope, Level::Member)
        .await?;
    let by = may_invite(&accounts.pool, &access).await?;
    // Making one needs a session too.
    let shown = access.caller.needs_session().is_ok();
    let all = accounts.invites(&access, None, by, shown).await?;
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

/// Somebody to invite.
#[derive(Deserialize, ToSchema)]
pub struct Invitee {
    target_email: String,
    #[serde(default)]
    name: String,
    /// 1 member, 8 admin, 15 owner. Not above the caller's own. Default 1.
    #[serde(default = "member")]
    level: i16,
    /// The caller has to be an admin of each.
    #[serde(default)]
    projects: Vec<InviteProject>,
}

#[derive(Deserialize, ToSchema)]
pub struct CreateInvite {
    #[serde(flatten)]
    invitee: Invitee,
    /// Stands in the mail.
    #[serde(default)]
    message: String,
    /// Default true. With false the answer has the link. Not possible if the organisation
    /// has `allowed_domains`, as only the mail shows that the address is theirs.
    #[serde(default = "yes")]
    send_email: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct CreateInvites {
    /// At most 20. If one is refused, none is made.
    invites: Vec<Invitee>,
    /// Stands in each mail.
    #[serde(default)]
    message: String,
    /// As for a single one.
    #[serde(default = "yes")]
    send_email: bool,
}

/// Needs an admin, or `members_can_invite`, and a session. Works for 3 days, and replaces
/// an earlier invite for the same address. Members only replace their own.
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
    let invites = vec![input.invitee];
    let new = accounts.invite_all(&headers, &id, invites, &input.message, input.send_email);
    // The fields are not in a list here.
    let new = new.await.map_err(|error| match error {
        ApiError::Invalid { code, detail, attr } => ApiError::Invalid {
            code,
            detail,
            attr: attr.map(|attr| attr.trim_start_matches("invites.0.").to_owned()),
        },
        error => error,
    })?;
    let new = new.into_iter().next().ok_or(ApiError::NotFound)?;
    Ok((StatusCode::CREATED, Json(new)))
}

/// Up to 20 people at once, with one message for all. The same rules as for a single one.
#[utoipa::path(post, path = "/api/organizations/{organization}/invites/bulk/",
    operation_id = "createInvites", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`")),
    request_body = CreateInvites,
    responses((status = 201, body = Vec<NewInvite>), (status = "4XX", body = ErrorBody)))]
pub async fn create_invites(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<CreateInvites>,
) -> Result<(StatusCode, Json<Vec<NewInvite>>), ApiError> {
    let CreateInvites {
        invites,
        message,
        send_email,
    } = input;
    let new = accounts.invite_all(&headers, &id, invites, &message, send_email);
    Ok((StatusCode::CREATED, Json(new.await?)))
}

/// Says at which one of a list it is.
fn at(index: usize, field: &str) -> String {
    format!("invites.{index}.{field}")
}

/// What stands in a mail to somebody who is invited.
struct Invitation<'a> {
    organization: &'a str,
    /// Empty if the person has no name.
    from: &'a str,
    name: &'a str,
    message: &'a str,
    link: &'a str,
}

impl Invitation<'_> {
    fn text(&self) -> String {
        let hello = match self.name {
            "" => String::new(),
            name => format!("Hello {name},\n\n"),
        };
        let organization = self.organization;
        let invited = match self.from {
            "" => format!("You are invited to join {organization}."),
            from => format!("{from} invites you to join {organization}."),
        };
        let message = match self.message {
            "" => String::new(),
            message => format!("\n\n{message}"),
        };
        let link = self.link;
        format!(
            "{hello}{invited}{message}\n\nOpen this link to accept:\n\n{link}\n\n\
             It works once, within {INVITE_DAYS} days.\n"
        )
    }
}

impl Accounts {
    async fn invite_all(
        &self,
        headers: &HeaderMap,
        organization: &str,
        invites: Vec<Invitee>,
        message: &str,
        send_email: bool,
    ) -> Result<Vec<NewInvite>, ApiError> {
        let scope = Scope::write("organization_member");
        let access = self.organization(headers, organization, scope, Level::Member);
        let access = access.await?;
        access.caller.needs_session()?;
        may_invite(&self.pool, &access).await?;
        if invites.is_empty() || invites.len() > MAX_INVITES {
            let detail = format!("Invite 1 to {MAX_INVITES} people at once.");
            return Err(ApiError::invalid("invites", detail));
        }
        let message = message.trim();
        let is_bad = |c: char| c.is_control() && c != '\n';
        if message.chars().count() > MAX_MESSAGE || message.chars().any(is_bad) {
            let detail = "Use at most 1,000 characters of plain text.";
            return Err(ApiError::invalid("message", detail));
        }
        let mut people: Vec<(Invitee, String)> = Vec::new();
        for (index, invitee) in invites.into_iter().enumerate() {
            let attr = at(index, "target_email");
            let email = clean_email(&attr, &invitee.target_email)?;
            let is_same = |(_, other): &(_, String)| other.eq_ignore_ascii_case(&email);
            if people.iter().any(is_same) {
                return Err(ApiError::invalid(&attr, "This address is there twice."));
            }
            if !invitee.name.trim().is_empty() {
                clean_name(&at(index, "name"), &invitee.name)?;
            }
            self.limits.mail.check(access.caller.user_id)?;
            people.push((invitee, email));
        }
        let mailer = self.mailer.as_ref().filter(|_| send_email);

        let (mut db, access) = self.change_organization(access, Hold::Changed).await?;
        let by = may_invite(&mut *db, &access).await?;
        let mut made = Vec::new();
        for (index, (invitee, email)) in people.iter().enumerate() {
            let person = (index, invitee, email.as_str());
            let how = (message, mailer.is_some());
            let new = self.insert_invite(&mut db, &access, by, person, how);
            made.push(new.await?);
        }
        let (name, from): (String, String) = sqlx::query_as(
            "SELECT o.name, u.name FROM organizations o, users u WHERE o.id = $1 AND u.id = $2",
        )
        .bind(access.id)
        .bind(access.caller.user_id)
        .fetch_one(&mut *db)
        .await?;
        db.commit().await?;

        let mails = made
            .iter()
            .zip(&people)
            .map(|((id, token), (invitee, email))| {
                let link = format!("{}/signup/{token}", self.site);
                let text = Invitation {
                    organization: &name,
                    from: &from,
                    name: invitee.name.trim(),
                    message,
                    link: &link,
                };
                let mail = Mail {
                    to: email.clone(),
                    subject: format!("Invitation to {name}"),
                    text: text.text(),
                    html: None,
                };
                async move {
                    let Some(mailer) = mailer else {
                        return (*id, false);
                    };
                    let sent = mailer.send(mail).await;
                    if let Err(error) = &sent {
                        tracing::error!(%error, "an invite was not sent");
                    }
                    (*id, sent.is_ok())
                }
            });
        let sent = futures::future::join_all(mails).await;
        let ids: Vec<Uuid> = sent.iter().map(|(id, _)| *id).collect();
        let mut stored = self.invites(&access, Some(&ids), None, true).await?;
        // In the order in which they were asked for.
        let new = sent.into_iter().filter_map(|(id, sent)| {
            let index = stored.iter().position(|invite| invite.id == id)?;
            Some(NewInvite {
                invite: stored.swap_remove(index),
                emailing_attempt_made: sent,
            })
        });
        Ok(new.collect())
    }

    /// Returns the id and the token of the link.
    async fn insert_invite(
        &self,
        db: &mut Transaction<'_, Postgres>,
        access: &OrganizationAccess,
        by: Option<i64>,
        (index, invitee, email): (usize, &Invitee, &str),
        (message, is_mailed): (&str, bool),
    ) -> Result<(Uuid, String), ApiError> {
        let (caller, own) = (access.caller.user_id, access.level);
        let level = level_input(invitee.level, own)?;
        let attr = at(index, "target_email");
        let fits = "SELECT address_allowed($2, allowed_domains), allowed_domains IS NOT NULL
             FROM organizations WHERE id = $1";
        let fits = sqlx::query_as(fits).bind(access.id).bind(email);
        let (fits, is_limited): (bool, bool) = fits.fetch_one(&mut **db).await?;
        if !fits {
            let detail =
                "This organization only lets in people with an address of its own domains.";
            return Err(ApiError::invalid(&attr, detail));
        }
        // Whoever has the link can sign up with the address. So the mail is the only proof that
        // it is theirs, and without a mail server there is none.
        if is_limited && !is_mailed && self.mailer.is_some() {
            let detail = "This organization only lets in people with an address of its own \
                          domains, so the invitation has to go to that address by e-mail.";
            return Err(ApiError::invalid("send_email", detail));
        }
        let is_member: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM organization_members m JOIN users u ON u.id = m.user_id
                 WHERE m.organization_id = $1 AND lower(u.email) = lower($2))",
        )
        .bind(access.id)
        .bind(email)
        .fetch_one(&mut **db)
        .await?;
        if is_member {
            return Err(ApiError::Invalid {
                code: "existing_member",
                detail: "This person is already a member.".into(),
                attr: Some(attr),
            });
        }
        sqlx::query(
            "DELETE FROM organization_invites
             WHERE organization_id = $1 AND lower(email) = lower($2) AND level <= $3
                 AND ($4::bigint IS NULL OR created_by = $4)",
        )
        .bind(access.id)
        .bind(email)
        .bind(own as i16)
        .bind(by)
        .execute(&mut **db)
        .await?;
        if by.is_some() {
            let is_invited: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM organization_invites
                     WHERE organization_id = $1 AND lower(email) = lower($2)
                         AND expires_at > now())",
            )
            .bind(access.id)
            .bind(email)
            .fetch_one(&mut **db)
            .await?;
            if is_invited {
                let detail = format!("Somebody else has already invited {email}.");
                return Err(ApiError::Conflict(detail));
            }
        }
        self.check_projects(db, access, index, &invitee.projects)
            .await?;
        let id = Uuid::new_v4();
        let token = random_token(if is_mailed { MAILED } else { "l" });
        let sealed = self.secrets.seal(&invite_purpose(id), token.as_bytes());
        sqlx::query(
            "INSERT INTO organization_invites (id, organization_id, email, level, token_hash,
                 created_by, expires_at, name, sealed_token, message)
             VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(days => $7), $8, $9, $10)",
        )
        .bind(id)
        .bind(access.id)
        .bind(email)
        .bind(level as i16)
        .bind(sha256(&token))
        .bind(caller)
        .bind(INVITE_DAYS)
        .bind(invitee.name.trim())
        .bind((!is_mailed).then_some(sealed))
        .bind(message)
        .execute(&mut **db)
        .await?;
        let projects = &invitee.projects;
        sqlx::query(
            "INSERT INTO organization_invite_projects (invite_id, project_id, is_admin)
             SELECT $1, * FROM unnest($2::bigint[], $3::boolean[]) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(projects.iter().map(|one| one.id).collect::<Vec<_>>())
        .bind(projects.iter().map(|one| one.is_admin).collect::<Vec<_>>())
        .execute(&mut **db)
        .await?;
        let detail = json!({ "level": level as i16 });
        let kind = "OrganizationInvite";
        record_in_organization(db, access.id, caller, kind, id, "created", detail).await?;
        Ok((id, token))
    }

    /// Nobody lets others into a project whose members they may not change.
    async fn check_projects(
        &self,
        db: &mut Transaction<'_, Postgres>,
        access: &OrganizationAccess,
        index: usize,
        projects: &[InviteProject],
    ) -> Result<(), ApiError> {
        if projects.is_empty() {
            return Ok(());
        }
        let which = Which {
            organization: Some(access.id),
            ..Which::default()
        };
        let rows = self.project_rows(&mut **db, &access.caller, which).await?;
        let may = |project: &InviteProject| {
            let row = rows.iter().find(|row| row.id == project.id);
            row.and_then(|row| row.level_of(&access.caller)) >= Some(Level::Admin)
        };
        if projects.iter().all(may) {
            return Ok(());
        }
        let detail = "Choose projects of this organization that you are an administrator of.";
        Err(ApiError::invalid(&at(index, "projects"), detail))
    }
}

/// Sends the invite again, with a new link that works for 3 days from now. The old link stops.
/// Needs an admin, or `members_can_invite` for one's own, a session, and a mail server.
#[utoipa::path(post, path = "/api/organizations/{organization}/invites/{invite}/resend/",
    operation_id = "resendInvite", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`"),
        ("invite" = Uuid, Path)),
    responses((status = 200, body = NewInvite), (status = "4XX", body = ErrorBody)))]
pub async fn resend_invite(
    Service(accounts): Service,
    Ids((id, invite)): Ids<(String, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<NewInvite>, ApiError> {
    let scope = Scope::write("organization_member");
    let access = accounts
        .organization(&headers, &id, scope, Level::Member)
        .await?;
    access.caller.needs_session()?;
    let (mut db, access) = accounts.change_organization(access, Hold::Changed).await?;
    let by = may_invite(&mut *db, &access).await?;
    let token = random_token(MAILED);
    // Whoever sends it answers for it from now on: it ends when they lose their rights.
    let updated: Option<(String, String, String, String, String)> = sqlx::query_as(
        "UPDATE organization_invites i SET token_hash = $5, sealed_token = NULL,
             expires_at = now() + make_interval(days => $6), created_by = $7
         FROM organizations o, users u
         WHERE i.id = $1 AND i.organization_id = $2 AND i.level <= $3
             AND ($4::bigint IS NULL OR i.created_by = $4)
             AND o.id = i.organization_id AND u.id = $7
             AND address_allowed(i.email, o.allowed_domains)
         RETURNING i.email, i.name, i.message, o.name, u.name",
    )
    .bind(invite)
    .bind(access.id)
    .bind(access.level as i16)
    .bind(by)
    .bind(sha256(&token))
    .bind(INVITE_DAYS)
    .bind(access.caller.user_id)
    .fetch_optional(&mut *db)
    .await?;
    let (email, name, message, organization, from) = updated.ok_or(ApiError::NotFound)?;
    let Some(mailer) = &accounts.mailer else {
        let detail = "This server cannot send mail. Make a new invite and pass its link on.";
        return Err(ApiError::Conflict(detail.into()));
    };
    accounts.limits.mail.check(access.caller.user_id)?;
    let (user, kind) = (access.caller.user_id, "OrganizationInvite");
    let detail = json!({});
    record_in_organization(&mut db, access.id, user, kind, invite, "sent_again", detail).await?;
    db.commit().await?;
    let link = format!("{}/signup/{token}", accounts.site);
    let text = Invitation {
        organization: &organization,
        from: &from,
        name: &name,
        message: &message,
        link: &link,
    };
    let mail = Mail {
        to: email,
        subject: format!("Invitation to {organization}"),
        text: text.text(),
        html: None,
    };
    let sent = mailer.send(mail).await;
    if let Err(error) = &sent {
        tracing::error!(%error, "an invite was not sent");
    }
    let wanted = [invite];
    let found = accounts.invites(&access, Some(&wanted), None, true).await;
    let invite = found?.pop().ok_or(ApiError::NotFound)?;
    Ok(Json(NewInvite {
        invite,
        emailing_attempt_made: sent.is_ok(),
    }))
}

/// Needs an admin, or `members_can_invite`: then only one's own. An invite above the
/// caller's level is not found.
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
        .organization(&headers, &id, scope, Level::Member)
        .await?;
    let (mut db, access) = accounts.change_organization(access, Hold::Changed).await?;
    let by = may_invite(&mut *db, &access).await?;
    let deleted = sqlx::query(
        "DELETE FROM organization_invites
         WHERE id = $1 AND organization_id = $2 AND level <= $3
             AND ($4::bigint IS NULL OR created_by = $4)",
    )
    .bind(invite)
    .bind(access.id)
    .bind(access.level as i16)
    .bind(by)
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

    #[test]
    fn domains() {
        let clean = |list: &[&str]| clean_domains(list.iter().map(|d| (*d).into()).collect());
        let all = clean(&[" Example.com ", "@b.example.org", "example.com"]).unwrap();
        assert_eq!(all, ["b.example.org", "example.com"]);
        assert!(clean(&[]).unwrap().is_empty());
        for bad in [
            "",
            "com",
            "a@example.com",
            "-a.com",
            "a..com",
            "a b.com",
            "*.com",
        ] {
            assert!(clean(&[bad]).is_err(), "{bad}");
        }
        assert!(clean(&["a.com"; 51]).is_err());
    }
}
