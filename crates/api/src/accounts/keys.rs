//! Personal API keys and the secret keys of environments. A key is shown once and
//! stored as a hash. Keys cannot make or change keys: that needs a session.

use std::collections::HashSet;
use std::hash::Hash;

use app_core::activity::{change, changes, only_name};
use app_core::auth::{Level, Scope};
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;
use uuid::Uuid;

use super::Accounts;
use super::access::{Caller, TEAM_KEY_PREFIX, Which};
use super::change::{Hold, Own};
use super::crypto::{key_hash, mask, random_token};
use super::http::{Body, Ids, Service, nullable};
use super::login::clean_name;
use super::oauth;
use super::organizations::UserBasic;

const PERSONAL_KEY_PREFIX: &str = "phx_";
/// Of one user. PostHog allows 10.
const MAX_KEYS: i64 = 50;
/// Of the scopes and the limits of a key.
const MAX_LIST: usize = 100;

/// PostHog's names. Those of features that we do not have are left out, so that
/// nobody makes a key that seems to do more than it does.
pub const SCOPE_OBJECTS: [&str; 38] = [
    "action",
    "activity_log",
    "alert",
    "annotation",
    "batch_export",
    "cohort",
    "comment",
    "dashboard",
    "dashboard_template",
    "early_access_feature",
    "error_tracking",
    "event_definition",
    "experiment",
    "export",
    "feature_flag",
    "group",
    "heatmap",
    "hog_function",
    "ingestion_warning",
    "insight",
    "insight_variable",
    "llm_analytics",
    "llm_prompt",
    "logs",
    "notebook",
    "organization",
    "organization_member",
    "person",
    "project",
    "property_definition",
    "query",
    "session_recording",
    "session_recording_playlist",
    "sharing_configuration",
    "subscription",
    "survey",
    "tracing",
    "user",
];

/// What a secret key of an environment can be for, as in PostHog.
const TEAM_KEY_SCOPES: [&str; 5] = [
    "experiment:read",
    "feature_flag:read",
    "logs:read",
    "logs:write",
    "person:write",
];

/// Without duplicates. Every request with the key reads the list.
fn short_list<T: Eq + Hash + Clone>(attr: &str, mut list: Vec<T>) -> Result<Vec<T>, ApiError> {
    if list.len() > MAX_LIST {
        let detail = format!("Use at most {MAX_LIST}.");
        return Err(ApiError::invalid(attr, detail));
    }
    let mut seen = HashSet::new();
    list.retain(|item| seen.insert(item.clone()));
    Ok(list)
}

fn check_scopes(
    scopes: Vec<String>,
    allowed: impl Fn(&str) -> bool,
) -> Result<Vec<String>, ApiError> {
    let scopes = short_list("scopes", scopes)?;
    if scopes.is_empty() {
        return Err(ApiError::invalid("scopes", "Choose at least one scope."));
    }
    if !scopes.iter().all(|scope| allowed(scope)) {
        let detail = "One of the scopes does not exist.";
        return Err(ApiError::invalid("scopes", detail));
    }
    Ok(scopes)
}

fn is_personal_scope(scope: &str) -> bool {
    scope == "*"
        || scope.split_once(':').is_some_and(|(object, action)| {
            SCOPE_OBJECTS.contains(&object) && matches!(action, "read" | "write")
        })
}

fn clean_description(text: &str) -> Result<String, ApiError> {
    let text = text.trim();
    let is_bad = |c: char| c.is_control() && c != '\n';
    if text.chars().count() > 1000 || text.chars().any(is_bad) {
        let detail = "Use at most 1,000 characters of plain text.";
        return Err(ApiError::invalid("description", detail));
    }
    Ok(text.to_owned())
}

fn check_expiry(expires_at: Option<DateTime<Utc>>) -> Result<(), ApiError> {
    if expires_at.is_some_and(|time| time <= Utc::now()) {
        let detail = "Expiry date must be in the future.";
        return Err(ApiError::invalid("expires_at", detail));
    }
    Ok(())
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct PersonalKey {
    id: String,
    label: String,
    /// What it is for, and where. May be empty.
    description: String,
    /// The key itself, only in the answer that creates it.
    #[sqlx(skip)]
    value: Option<String>,
    mask_value: String,
    created_at: DateTime<Utc>,
    /// Correct to the hour.
    last_used_at: Option<DateTime<Utc>>,
    expires_at: Option<DateTime<Utc>>,
    /// `*`, or a list such as `insight:read`.
    scopes: Vec<String>,
    /// Null: every environment of the user.
    scoped_teams: Option<Vec<i64>>,
    /// Null: every organisation of the user.
    scoped_organizations: Option<Vec<Uuid>>,
    /// Only of a connected app: the environment that it uses if it is told none.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    default_team: Option<i64>,
}

async fn personal_keys(
    db: impl sqlx::PgExecutor<'_>,
    user_id: i64,
    id: Option<&str>,
) -> Result<Vec<PersonalKey>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, label, description, mask_value, created_at, last_used_at, expires_at, scopes,
             scoped_teams, scoped_organizations
         FROM personal_api_keys WHERE user_id = $1 AND ($2::text IS NULL OR id = $2)
         ORDER BY created_at DESC, id",
    )
    .bind(user_id)
    .bind(id)
    .fetch_all(db)
    .await
}

impl Accounts {
    /// An empty list means no limit, as in PostHog's API. Stored as null: an empty
    /// list in the database allows nothing.
    pub(super) async fn check_limits(
        &self,
        caller: &Caller,
        teams: Option<Vec<i64>>,
        organizations: Option<Vec<Uuid>>,
    ) -> Result<(Option<Vec<i64>>, Option<Vec<Uuid>>), ApiError> {
        let teams = short_list("scoped_teams", teams.unwrap_or_default())?;
        let teams = Some(teams).filter(|teams| !teams.is_empty());
        let attr = "scoped_organizations";
        let organizations = short_list(attr, organizations.unwrap_or_default())?;
        let organizations = Some(organizations).filter(|all| !all.is_empty());
        if let Some(chosen) = &teams {
            let projects = self.visible_projects(caller, Which::default()).await?;
            let own = projects.iter().flat_map(|project| &project.environments);
            let own: HashSet<i64> = own.map(|team| team.id).collect();
            if !chosen.iter().all(|id| own.contains(id)) {
                let detail = "You must be a member of all teams that you are scoping the key to.";
                return Err(ApiError::invalid("scoped_teams", detail));
            }
        }
        if let Some(chosen) = &organizations {
            let own = self.organizations_of(caller).await?;
            if !chosen.iter().all(|id| own.iter().any(|own| own.id == *id)) {
                let detail =
                    "You must be a member of all organizations that you are scoping the key to.";
                return Err(ApiError::invalid(attr, detail));
            }
        }
        Ok((teams, organizations))
    }
}

/// The caller's own keys. Needs a session.
#[utoipa::path(get, path = "/api/personal_api_keys/", operation_id = "listPersonalApiKeys",
    tag = "api keys",
    responses((status = 200, body = Vec<PersonalKey>), (status = "4XX", body = ErrorBody)))]
pub async fn list_personal(
    Service(accounts): Service,
    headers: HeaderMap,
) -> Result<Json<Vec<PersonalKey>>, ApiError> {
    let caller = accounts.signed_in(&headers, false).await?;
    let keys = personal_keys(&accounts.pool, caller.user_id, None).await?;
    Ok(Json(keys))
}

#[derive(Deserialize, ToSchema)]
pub struct CreatePersonalKey {
    label: String,
    #[serde(default)]
    description: String,
    scopes: Vec<String>,
    /// Ids of environments. None or empty: no limit.
    #[serde(default)]
    scoped_teams: Option<Vec<i64>>,
    /// None or empty: no limit.
    #[serde(default)]
    scoped_organizations: Option<Vec<Uuid>>,
    #[serde(default)]
    expires_at: Option<DateTime<Utc>>,
}

/// The key acts as the user, within its limits, and never gets more than the user
/// has when it is used. Needs a session.
#[utoipa::path(post, path = "/api/personal_api_keys/", operation_id = "createPersonalApiKey",
    tag = "api keys", request_body = CreatePersonalKey,
    responses((status = 201, body = PersonalKey), (status = "4XX", body = ErrorBody)))]
pub async fn create_personal(
    Service(accounts): Service,
    headers: HeaderMap,
    Body(input): Body<CreatePersonalKey>,
) -> Result<(StatusCode, Json<PersonalKey>), ApiError> {
    let mut caller = accounts.signed_in(&headers, true).await?;
    // Their session gets in nowhere, and a key would: see `Rules::check`.
    if caller.second_factor_due && !caller.has_2fa {
        return Err(ApiError::Refused(
            "Set up a second factor first. Then make the key.",
        ));
    }
    let label = clean_name("label", &input.label)?;
    let description = clean_description(&input.description)?;
    let scopes = check_scopes(input.scopes, is_personal_scope)?;
    check_expiry(input.expires_at)?;
    let limits = accounts.check_limits(&caller, input.scoped_teams, input.scoped_organizations);
    let (teams, organizations) = limits.await?;
    // One at a time, or several could all be the last one that is allowed.
    let mut own = accounts.change_own(&mut caller, None).await?;
    let count = sqlx::query_scalar("SELECT count(*) FROM personal_api_keys WHERE user_id = $1");
    let count: i64 = count.bind(caller.user_id).fetch_one(&mut *own.db).await?;
    if count >= MAX_KEYS {
        let detail = "You have too many keys. Remove one first.";
        return Err(ApiError::Conflict(detail.into()));
    }
    let key = random_token(PERSONAL_KEY_PREFIX);
    let id: String = sqlx::query_scalar(
        "INSERT INTO personal_api_keys (user_id, label, secure_value, mask_value, scopes,
             scoped_teams, scoped_organizations, expires_at, description)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(caller.user_id)
    .bind(label)
    .bind(key_hash(&key))
    .bind(mask(&key))
    .bind(scopes)
    .bind(teams)
    .bind(organizations)
    .bind(input.expires_at)
    .bind(description)
    .fetch_one(&mut *own.db)
    .await?;
    let key = finish(own, &id, "created", None, Some(key)).await?;
    Ok((StatusCode::CREATED, key))
}

/// What a person allowed a connected app, in the form of a key.
async fn grant_as_key(accounts: &Accounts, id: &str) -> Result<PersonalKey, ApiError> {
    let key = sqlx::query_as(
        "SELECT $2::text || g.id::text AS id, c.name AS label, '' AS description,
             '' AS mask_value, g.created_at,
             g.last_used_at, NULL::timestamptz AS expires_at, g.scopes, g.scoped_teams,
             g.scoped_organizations, g.default_team
         FROM oauth_grants g JOIN oauth_clients c ON c.id = g.client_id WHERE g.id = $1::text::uuid",
    );
    let key = key.bind(id).bind(oauth::GRANT);
    let key = key.fetch_optional(&accounts.pool).await?;
    key.ok_or(ApiError::NotFound)
}

/// `@current` is the key that the request is made with. Other ids need a session.
#[utoipa::path(get, path = "/api/personal_api_keys/{id}/", operation_id = "getPersonalApiKey",
    tag = "api keys", params(("id" = String, Path, description = "Id, or `@current`")),
    responses((status = 200, body = PersonalKey), (status = "4XX", body = ErrorBody)))]
pub async fn get_personal(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<PersonalKey>, ApiError> {
    let (user_id, id) = if id == "@current" {
        let (user_id, id, scopes) = accounts.own_limits(&headers).await?;
        if let Some(grant) = id.strip_prefix(oauth::GRANT) {
            let mut key = grant_as_key(&accounts, grant).await?;
            // A token can have less than the app.
            key.scopes = scopes;
            return Ok(Json(key));
        }
        (user_id, id)
    } else {
        (accounts.signed_in(&headers, false).await?.user_id, id)
    };
    let mut keys = personal_keys(&accounts.pool, user_id, Some(&id)).await?;
    keys.pop().map(Json).ok_or(ApiError::NotFound)
}

#[derive(Deserialize, ToSchema)]
pub struct UpdatePersonalKey {
    label: Option<String>,
    description: Option<String>,
    scopes: Option<Vec<String>>,
    /// Null or empty: no limit.
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<Vec<i64>>)]
    scoped_teams: Option<Option<Vec<i64>>>,
    /// Null or empty: no limit.
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<Vec<Uuid>>)]
    scoped_organizations: Option<Option<Vec<Uuid>>>,
    /// Null: does not expire.
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<DateTime<Utc>>)]
    expires_at: Option<Option<DateTime<Utc>>>,
}

/// Changes only what is sent. Needs a session.
#[utoipa::path(patch, path = "/api/personal_api_keys/{id}/",
    operation_id = "updatePersonalApiKey", tag = "api keys", params(("id" = String, Path)),
    request_body = UpdatePersonalKey,
    responses((status = 200, body = PersonalKey), (status = "4XX", body = ErrorBody)))]
pub async fn update_personal(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<UpdatePersonalKey>,
) -> Result<Json<PersonalKey>, ApiError> {
    let mut caller = accounts.signed_in(&headers, true).await?;
    let user_id = caller.user_id;
    let label = input.label.map(|label| clean_name("label", &label));
    let label = label.transpose()?;
    let description = input.description.as_deref().map(clean_description);
    let description = description.transpose()?;
    let scopes = input.scopes;
    let scopes = scopes.map(|scopes| check_scopes(scopes, is_personal_scope));
    let scopes = scopes.transpose()?;
    check_expiry(input.expires_at.flatten())?;
    let sets_teams = input.scoped_teams.is_some();
    let sets_organizations = input.scoped_organizations.is_some();
    let (teams, organizations) = (input.scoped_teams, input.scoped_organizations);
    let limits = accounts.check_limits(&caller, teams.flatten(), organizations.flatten());
    let (teams, organizations) = limits.await?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    let old = personal_keys(&mut *own.db, user_id, Some(&id)).await?.pop();
    let old = old.ok_or(ApiError::NotFound)?;
    sqlx::query(
        "UPDATE personal_api_keys SET label = coalesce($3, label), scopes = coalesce($4, scopes),
             scoped_teams = CASE WHEN $5 THEN $6 ELSE scoped_teams END,
             scoped_organizations = CASE WHEN $7 THEN $8 ELSE scoped_organizations END,
             expires_at = CASE WHEN $9 THEN $10 ELSE expires_at END,
             description = coalesce($11, description)
         WHERE id = $1 AND user_id = $2",
    )
    .bind(&id)
    .bind(user_id)
    .bind(label)
    .bind(scopes)
    .bind(sets_teams)
    .bind(teams)
    .bind(sets_organizations)
    .bind(organizations)
    .bind(input.expires_at.is_some())
    .bind(input.expires_at.flatten())
    .bind(description)
    .execute(&mut *own.db)
    .await?;
    finish(own, &id, "updated", Some(old), None).await
}

/// Every organization that the key reaches has this in its log. So where else the key works is
/// only named, and the key itself is never part of it.
fn changes_of(old: &PersonalKey, new: &PersonalKey) -> Vec<Value> {
    let (before, after) = (json!(old), json!(new));
    let mut all = changes(&before, &after, &["label", "scopes", "expires_at"]);
    let others = ["description", "scoped_teams", "scoped_organizations"];
    let others = others
        .iter()
        .filter(|field| before[**field] != after[**field]);
    all.extend(others.map(|field| only_name(field)));
    all
}

async fn finish(
    mut own: Own,
    id: &str,
    action: &str,
    old: Option<PersonalKey>,
    value: Option<String>,
) -> Result<Json<PersonalKey>, ApiError> {
    let key = personal_keys(&mut *own.db, own.user_id, Some(id))
        .await?
        .pop();
    let mut key = key.ok_or(ApiError::NotFound)?;
    let mut detail = json!({ "name": key.label });
    if let Some(old) = old {
        detail["changes"] = json!(changes_of(&old, &key));
    }
    key.value = value;
    own.only(key.scoped_organizations.as_deref());
    own.record("PersonalAPIKey", id, action, detail).await?;
    own.db.commit().await?;
    Ok(Json(key))
}

/// The key stops working at once. Needs a session.
#[utoipa::path(delete, path = "/api/personal_api_keys/{id}/",
    operation_id = "deletePersonalApiKey", tag = "api keys", params(("id" = String, Path)),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn delete_personal(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let mut caller = accounts.signed_in(&headers, true).await?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    let only: Option<Option<Vec<Uuid>>> = sqlx::query_scalar(
        "DELETE FROM personal_api_keys WHERE id = $1 AND user_id = $2
         RETURNING scoped_organizations",
    )
    .bind(&id)
    .bind(caller.user_id)
    .fetch_optional(&mut *own.db)
    .await?;
    let only = only.ok_or(ApiError::NotFound)?;
    own.only(only.as_deref());
    own.record("PersonalAPIKey", id, "deleted", json!({}))
        .await?;
    own.db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Gives the key a new value. The old one stops working at once. Needs a session.
#[utoipa::path(post, path = "/api/personal_api_keys/{id}/roll/",
    operation_id = "rollPersonalApiKey", tag = "api keys", params(("id" = String, Path)),
    responses((status = 200, body = PersonalKey), (status = "4XX", body = ErrorBody)))]
pub async fn roll_personal(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<PersonalKey>, ApiError> {
    let mut caller = accounts.signed_in(&headers, true).await?;
    let key = random_token(PERSONAL_KEY_PREFIX);
    let mut own = accounts.change_own(&mut caller, None).await?;
    let updated = sqlx::query(
        "UPDATE personal_api_keys SET secure_value = $3, mask_value = $4, last_used_at = NULL
         WHERE id = $1 AND user_id = $2",
    )
    .bind(&id)
    .bind(caller.user_id)
    .bind(key_hash(&key))
    .bind(mask(&key))
    .execute(&mut *own.db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    finish(own, &id, "rolled", None, Some(key)).await
}

/// The columns of [`SecretKey`]. People who have left the organisation are not named.
macro_rules! secret_keys {
    ($before:literal, $after:literal) => {
        concat!(
            $before,
            " id, label, mask_value, scopes, created_at, last_used_at, expires_at, last_rolled_at,
                 (SELECT jsonb_build_object('uuid', u.uuid, 'name', u.name, 'email', u.email,
                      'picture', u.picture)
                  FROM teams t JOIN projects p ON p.id = t.project_id
                  JOIN organization_members m ON m.organization_id = p.organization_id
                  JOIN users u ON u.id = m.user_id
                  WHERE t.id = team_secret_keys.team_id AND u.id = team_secret_keys.created_by)
                 AS created_by ",
            $after
        )
    };
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct SecretKey {
    id: Uuid,
    label: String,
    /// The key itself, only in the answer that creates it.
    #[sqlx(skip)]
    value: Option<String>,
    mask_value: String,
    scopes: Vec<String>,
    /// Null for old keys, and if the person has left the organisation.
    #[sqlx(json(nullable))]
    created_by: Option<UserBasic>,
    created_at: DateTime<Utc>,
    /// Correct to the hour. Null after a new value until that is used.
    last_used_at: Option<DateTime<Utc>>,
    /// When it last got a new value.
    last_rolled_at: Option<DateTime<Utc>>,
    /// From then on it does not work. Null: it works until it is revoked.
    expires_at: Option<DateTime<Utc>>,
}

/// Secret keys of the environment that are not revoked, also expired ones. Needs an admin of
/// the project.
#[utoipa::path(get, path = "/api/environments/{environment}/project_secret_api_keys/",
    operation_id = "listSecretKeys", tag = "api keys",
    params(("environment" = String, Path, description = "Id, or `@current`")),
    responses((status = 200, body = Vec<SecretKey>), (status = "4XX", body = ErrorBody)))]
pub async fn list_secret(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<Vec<SecretKey>>, ApiError> {
    let scope = Scope::read("project");
    let access = accounts.environment_access(&headers, &id, scope, Level::Admin);
    let keys = sqlx::query_as(secret_keys!(
        "SELECT",
        "FROM team_secret_keys WHERE team_id = $1 AND revoked_at IS NULL
         ORDER BY team_secret_keys.created_at DESC, id"
    ))
    .bind(access.await?.0)
    .fetch_all(&accounts.pool)
    .await?;
    Ok(Json(keys))
}

#[derive(Deserialize, ToSchema)]
pub struct CreateSecretKey {
    label: String,
    /// Default: `feature_flag:read`, for flag evaluation in server SDKs.
    scopes: Option<Vec<String>>,
    #[serde(default)]
    expires_at: Option<DateTime<Utc>>,
}

/// A key for servers. It belongs to the environment and stays when its creator
/// leaves. Needs an admin of the project with a session.
#[utoipa::path(post, path = "/api/environments/{environment}/project_secret_api_keys/",
    operation_id = "createSecretKey", tag = "api keys",
    params(("environment" = String, Path, description = "Id, or `@current`")),
    request_body = CreateSecretKey,
    responses((status = 201, body = SecretKey), (status = "4XX", body = ErrorBody)))]
pub async fn create_secret(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<CreateSecretKey>,
) -> Result<(StatusCode, Json<SecretKey>), ApiError> {
    let scope = Scope::write("project");
    let access = accounts.environment_access(&headers, &id, scope, Level::Admin);
    let (team, reach) = access.await?;
    reach.caller.needs_session()?;
    let label = clean_name("label", &input.label)?;
    let default = || vec!["feature_flag:read".to_owned()];
    let scopes = input.scopes.unwrap_or_else(default);
    let scopes = check_scopes(scopes, |scope| TEAM_KEY_SCOPES.contains(&scope))?;
    check_expiry(input.expires_at)?;
    let key = random_token(TEAM_KEY_PREFIX);
    let (mut db, reach) = accounts.change_project(reach, Hold::Changed).await?;
    let mut new: SecretKey = sqlx::query_as(secret_keys!(
        "INSERT INTO team_secret_keys (team_id, label, secure_value, mask_value, scopes,
             created_by, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING",
        ""
    ))
    .bind(team)
    .bind(label)
    .bind(key_hash(&key))
    .bind(mask(&key))
    .bind(scopes)
    .bind(reach.caller.user_id)
    .bind(input.expires_at)
    .fetch_one(&mut *db)
    .await?;
    let detail = json!({ "name": new.label, "scopes": new.scopes });
    let kind = "ProjectSecretAPIKey";
    let entry = reach.record(&mut db, Some(team), kind, new.id, "created", detail);
    entry.await?;
    db.commit().await?;
    new.value = Some(key);
    Ok((StatusCode::CREATED, Json(new)))
}

#[derive(Deserialize, ToSchema)]
pub struct UpdateSecretKey {
    label: Option<String>,
    scopes: Option<Vec<String>>,
    /// Null: does not expire.
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<DateTime<Utc>>)]
    expires_at: Option<Option<DateTime<Utc>>>,
}

/// Changes only what is sent. Needs an admin of the project with a session.
#[utoipa::path(patch, path = "/api/environments/{environment}/project_secret_api_keys/{key}/",
    operation_id = "updateSecretKey", tag = "api keys",
    params(("environment" = String, Path, description = "Id, or `@current`"),
        ("key" = Uuid, Path)),
    request_body = UpdateSecretKey,
    responses((status = 200, body = SecretKey), (status = "4XX", body = ErrorBody)))]
pub async fn update_secret(
    Service(accounts): Service,
    Ids((id, key)): Ids<(String, Uuid)>,
    headers: HeaderMap,
    Body(input): Body<UpdateSecretKey>,
) -> Result<Json<SecretKey>, ApiError> {
    let scope = Scope::write("project");
    let access = accounts.environment_access(&headers, &id, scope, Level::Admin);
    let (team, reach) = access.await?;
    reach.caller.needs_session()?;
    let label = input.label.map(|label| clean_name("label", &label));
    let label = label.transpose()?;
    let check = |scopes| check_scopes(scopes, |scope| TEAM_KEY_SCOPES.contains(&scope));
    let scopes = input.scopes.map(check).transpose()?;
    check_expiry(input.expires_at.flatten())?;
    let (mut db, reach) = accounts.change_project(reach, Hold::Changed).await?;
    let old: Option<(String, Vec<String>, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT label, scopes, expires_at FROM team_secret_keys
         WHERE id = $1 AND team_id = $2 AND revoked_at IS NULL",
    )
    .bind(key)
    .bind(team)
    .fetch_optional(&mut *db)
    .await?;
    let (old_label, old_scopes, old_expiry) = old.ok_or(ApiError::NotFound)?;
    let new: SecretKey = sqlx::query_as(secret_keys!(
        "UPDATE team_secret_keys SET label = coalesce($2, label), scopes = coalesce($3, scopes),
             expires_at = CASE WHEN $4 THEN $5 ELSE expires_at END
         WHERE id = $1 RETURNING",
        ""
    ))
    .bind(key)
    .bind(label)
    .bind(scopes)
    .bind(input.expires_at.is_some())
    .bind(input.expires_at.flatten())
    .fetch_one(&mut *db)
    .await?;
    let changes: Vec<Value> = [
        change("label", &json!(old_label), &json!(new.label)),
        change("scopes", &json!(old_scopes), &json!(new.scopes)),
        change("expires_at", &json!(old_expiry), &json!(new.expires_at)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let detail = json!({ "name": new.label, "changes": changes });
    let kind = "ProjectSecretAPIKey";
    let entry = reach.record(&mut db, Some(team), kind, key, "updated", detail);
    entry.await?;
    db.commit().await?;
    Ok(Json(new))
}

/// Gives the key a new value. The old one stops working at once. When it expires stays as it
/// is. Needs an admin of the project with a session.
#[utoipa::path(post,
    path = "/api/environments/{environment}/project_secret_api_keys/{key}/roll/",
    operation_id = "rollSecretKey", tag = "api keys",
    params(("environment" = String, Path, description = "Id, or `@current`"),
        ("key" = Uuid, Path)),
    responses((status = 200, body = SecretKey), (status = "4XX", body = ErrorBody)))]
pub async fn roll_secret(
    Service(accounts): Service,
    Ids((id, key)): Ids<(String, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<SecretKey>, ApiError> {
    let scope = Scope::write("project");
    let access = accounts.environment_access(&headers, &id, scope, Level::Admin);
    let (team, reach) = access.await?;
    reach.caller.needs_session()?;
    let value = random_token(TEAM_KEY_PREFIX);
    let (mut db, reach) = accounts.change_project(reach, Hold::Changed).await?;
    let new: Option<SecretKey> = sqlx::query_as(secret_keys!(
        "UPDATE team_secret_keys SET secure_value = $3, mask_value = $4, last_used_at = NULL,
             last_rolled_at = now()
         WHERE id = $1 AND team_id = $2 AND revoked_at IS NULL RETURNING",
        ""
    ))
    .bind(key)
    .bind(team)
    .bind(key_hash(&value))
    .bind(mask(&value))
    .fetch_optional(&mut *db)
    .await?;
    let mut new = new.ok_or(ApiError::NotFound)?;
    let detail = json!({ "name": new.label });
    let kind = "ProjectSecretAPIKey";
    let entry = reach.record(&mut db, Some(team), kind, key, "rolled", detail);
    entry.await?;
    db.commit().await?;
    new.value = Some(value);
    Ok(Json(new))
}

/// The key stops working at once. Needs an admin of the project with a session.
#[utoipa::path(delete, path = "/api/environments/{environment}/project_secret_api_keys/{key}/",
    operation_id = "revokeSecretKey", tag = "api keys",
    params(("environment" = String, Path, description = "Id, or `@current`"),
        ("key" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn revoke_secret(
    Service(accounts): Service,
    Ids((id, key)): Ids<(String, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let scope = Scope::write("project");
    let access = accounts.environment_access(&headers, &id, scope, Level::Admin);
    let (team, reach) = access.await?;
    reach.caller.needs_session()?;
    let (mut db, reach) = accounts.change_project(reach, Hold::Changed).await?;
    // Kept as revoked, so that a second migration run does not bring it back.
    let revoked: Option<String> = sqlx::query_scalar(
        "UPDATE team_secret_keys SET revoked_at = now()
         WHERE id = $1 AND team_id = $2 AND revoked_at IS NULL RETURNING label",
    )
    .bind(key)
    .bind(team)
    .fetch_optional(&mut *db)
    .await?;
    let detail = json!({ "name": revoked.ok_or(ApiError::NotFound)? });
    let kind = "ProjectSecretAPIKey";
    let entry = reach.record(&mut db, Some(team), kind, key, "revoked", detail);
    entry.await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
