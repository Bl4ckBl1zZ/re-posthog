//! Personal API keys and the secret keys of environments. A key is shown once and
//! stored as a hash. Keys cannot make or change keys: that needs a session.

use app_core::auth::{Level, Scope};
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use uuid::Uuid;

use super::Accounts;
use super::access::{Caller, TEAM_KEY_PREFIX};
use super::activity::{Entry, record, record_for_user};
use super::crypto::{key_hash, mask, random_token};
use super::http::{Body, Ids, Service, nullable};
use super::login::clean_name;

const PERSONAL_KEY_PREFIX: &str = "phx_";
/// Of one user. PostHog allows 10.
const MAX_KEYS: i64 = 50;

/// PostHog's names. Those of features that we do not have are left out, so that
/// nobody makes a key that seems to do more than it does.
const SCOPE_OBJECTS: [&str; 33] = [
    "action",
    "activity_log",
    "annotation",
    "batch_export",
    "cohort",
    "comment",
    "dashboard",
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
    "llm_analytics",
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

fn check_scopes(scopes: &[String], allowed: impl Fn(&str) -> bool) -> Result<(), ApiError> {
    if scopes.is_empty() {
        return Err(ApiError::invalid("scopes", "Choose at least one scope."));
    }
    match scopes.iter().find(|scope| !allowed(scope)) {
        Some(_) => Err(ApiError::invalid(
            "scopes",
            "One of the scopes does not exist.",
        )),
        None => Ok(()),
    }
}

fn is_personal_scope(scope: &str) -> bool {
    scope == "*"
        || scope.split_once(':').is_some_and(|(object, action)| {
            SCOPE_OBJECTS.contains(&object) && matches!(action, "read" | "write")
        })
}

fn check_expiry(expires_at: Option<DateTime<Utc>>) -> Result<(), ApiError> {
    if expires_at.is_some_and(|time| time <= Utc::now()) {
        let detail = "Expiry date must be in the future.";
        return Err(ApiError::invalid("expires_at", detail));
    }
    Ok(())
}

#[derive(Serialize, ToSchema)]
pub struct PersonalKey {
    id: String,
    label: String,
    /// The key itself, only in the answer that creates it.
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
}

#[derive(sqlx::FromRow)]
struct KeyRow {
    id: String,
    label: String,
    mask_value: String,
    created_at: DateTime<Utc>,
    last_used_at: Option<DateTime<Utc>>,
    expires_at: Option<DateTime<Utc>>,
    scopes: Vec<String>,
    scoped_teams: Option<Vec<i64>>,
    scoped_organizations: Option<Vec<Uuid>>,
}

impl KeyRow {
    fn with(self, value: Option<String>) -> PersonalKey {
        PersonalKey {
            id: self.id,
            label: self.label,
            value,
            mask_value: self.mask_value,
            created_at: self.created_at,
            last_used_at: self.last_used_at,
            expires_at: self.expires_at,
            scopes: self.scopes,
            scoped_teams: self.scoped_teams,
            scoped_organizations: self.scoped_organizations,
        }
    }
}

async fn personal_keys(
    db: impl sqlx::PgExecutor<'_>,
    user_id: i64,
    id: Option<&str>,
) -> Result<Vec<KeyRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, label, mask_value, created_at, last_used_at, expires_at, scopes,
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
    async fn check_limits(
        &self,
        caller: &Caller,
        teams: Option<Vec<i64>>,
        organizations: Option<Vec<Uuid>>,
    ) -> Result<(Option<Vec<i64>>, Option<Vec<Uuid>>), ApiError> {
        let teams = teams.filter(|teams| !teams.is_empty());
        let organizations = organizations.filter(|organizations| !organizations.is_empty());
        for id in teams.iter().flatten() {
            if self.environment_of(caller, *id).await?.is_none() {
                let detail = "You must be a member of all teams that you are scoping the key to.";
                return Err(ApiError::invalid("scoped_teams", detail));
            }
        }
        if let Some(chosen) = &organizations {
            let own = self.organizations_of(caller).await?;
            if !chosen.iter().all(|id| own.iter().any(|own| own.id == *id)) {
                let detail =
                    "You must be a member of all organizations that you are scoping the key to.";
                return Err(ApiError::invalid("scoped_organizations", detail));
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
    Ok(Json(keys.into_iter().map(|key| key.with(None)).collect()))
}

#[derive(Deserialize, ToSchema)]
pub struct CreatePersonalKey {
    label: String,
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
    let caller = accounts.signed_in(&headers, true).await?;
    let label = clean_name("label", &input.label)?;
    check_scopes(&input.scopes, is_personal_scope)?;
    check_expiry(input.expires_at)?;
    let limits = accounts.check_limits(&caller, input.scoped_teams, input.scoped_organizations);
    let (teams, organizations) = limits.await?;
    let count = sqlx::query_scalar("SELECT count(*) FROM personal_api_keys WHERE user_id = $1");
    let count: i64 = count.bind(caller.user_id).fetch_one(&accounts.pool).await?;
    if count >= MAX_KEYS {
        let detail = "You have too many keys. Remove one first.";
        return Err(ApiError::Conflict(detail.into()));
    }
    let key = random_token(PERSONAL_KEY_PREFIX);
    let mut db = accounts.pool.begin().await?;
    let id: String = sqlx::query_scalar(
        "INSERT INTO personal_api_keys (user_id, label, secure_value, mask_value, scopes,
             scoped_teams, scoped_organizations, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
    )
    .bind(caller.user_id)
    .bind(label)
    .bind(key_hash(&key))
    .bind(mask(&key))
    .bind(input.scopes)
    .bind(teams)
    .bind(&organizations)
    .bind(input.expires_at)
    .fetch_one(&mut *db)
    .await?;
    let only = organizations.as_deref();
    record_for_user(
        &mut db,
        caller.user_id,
        "PersonalAPIKey",
        &id,
        "created",
        only,
    )
    .await?;
    let mut keys = personal_keys(&mut *db, caller.user_id, Some(&id)).await?;
    db.commit().await?;
    let row = keys.pop().ok_or(ApiError::NotFound)?;
    Ok((StatusCode::CREATED, Json(row.with(Some(key)))))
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
        accounts.own_key(&headers).await?
    } else {
        (accounts.signed_in(&headers, false).await?.user_id, id)
    };
    let mut keys = personal_keys(&accounts.pool, user_id, Some(&id)).await?;
    let row = keys.pop().ok_or(ApiError::NotFound)?;
    Ok(Json(row.with(None)))
}

#[derive(Deserialize, ToSchema)]
pub struct UpdatePersonalKey {
    label: Option<String>,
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
    let caller = accounts.signed_in(&headers, true).await?;
    let user_id = caller.user_id;
    let label = input.label.map(|label| clean_name("label", &label));
    let label = label.transpose()?;
    if let Some(scopes) = &input.scopes {
        check_scopes(scopes, is_personal_scope)?;
    }
    check_expiry(input.expires_at.flatten())?;
    let sets_teams = input.scoped_teams.is_some();
    let sets_organizations = input.scoped_organizations.is_some();
    let (teams, organizations) = (input.scoped_teams, input.scoped_organizations);
    let limits = accounts.check_limits(&caller, teams.flatten(), organizations.flatten());
    let (teams, organizations) = limits.await?;
    let mut db = accounts.pool.begin().await?;
    let updated = sqlx::query(
        "UPDATE personal_api_keys SET label = coalesce($3, label), scopes = coalesce($4, scopes),
             scoped_teams = CASE WHEN $5 THEN $6 ELSE scoped_teams END,
             scoped_organizations = CASE WHEN $7 THEN $8 ELSE scoped_organizations END,
             expires_at = CASE WHEN $9 THEN $10 ELSE expires_at END
         WHERE id = $1 AND user_id = $2",
    )
    .bind(&id)
    .bind(user_id)
    .bind(label)
    .bind(input.scopes)
    .bind(sets_teams)
    .bind(teams)
    .bind(sets_organizations)
    .bind(organizations)
    .bind(input.expires_at.is_some())
    .bind(input.expires_at.flatten())
    .execute(&mut *db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    finish(db, user_id, &id, "updated", None).await
}

async fn finish(
    mut db: sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: i64,
    id: &str,
    action: &str,
    value: Option<String>,
) -> Result<Json<PersonalKey>, ApiError> {
    let row = personal_keys(&mut *db, user_id, Some(id)).await?.pop();
    let row = row.ok_or(ApiError::NotFound)?;
    let only = row.scoped_organizations.as_deref();
    record_for_user(&mut db, user_id, "PersonalAPIKey", id, action, only).await?;
    db.commit().await?;
    Ok(Json(row.with(value)))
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
    let caller = accounts.signed_in(&headers, true).await?;
    let mut db = accounts.pool.begin().await?;
    let only: Option<Option<Vec<Uuid>>> = sqlx::query_scalar(
        "DELETE FROM personal_api_keys WHERE id = $1 AND user_id = $2
         RETURNING scoped_organizations",
    )
    .bind(&id)
    .bind(caller.user_id)
    .fetch_optional(&mut *db)
    .await?;
    let only = only.ok_or(ApiError::NotFound)?;
    let kind = "PersonalAPIKey";
    record_for_user(
        &mut db,
        caller.user_id,
        kind,
        &id,
        "deleted",
        only.as_deref(),
    )
    .await?;
    db.commit().await?;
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
    let user_id = accounts.signed_in(&headers, true).await?.user_id;
    let key = random_token(PERSONAL_KEY_PREFIX);
    let mut db = accounts.pool.begin().await?;
    let updated = sqlx::query(
        "UPDATE personal_api_keys SET secure_value = $3, mask_value = $4, last_used_at = NULL
         WHERE id = $1 AND user_id = $2",
    )
    .bind(&id)
    .bind(user_id)
    .bind(key_hash(&key))
    .bind(mask(&key))
    .execute(&mut *db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    finish(db, user_id, &id, "rolled", Some(key)).await
}

#[derive(Serialize, ToSchema)]
pub struct SecretKey {
    id: Uuid,
    label: String,
    /// The key itself, only in the answer that creates it.
    value: Option<String>,
    mask_value: String,
    scopes: Vec<String>,
    created_at: DateTime<Utc>,
    /// Correct to the hour.
    last_used_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct SecretKeyRow {
    id: Uuid,
    label: String,
    mask_value: String,
    scopes: Vec<String>,
    created_at: DateTime<Utc>,
    last_used_at: Option<DateTime<Utc>>,
}

impl SecretKeyRow {
    fn with(self, value: Option<String>) -> SecretKey {
        SecretKey {
            id: self.id,
            label: self.label,
            value,
            mask_value: self.mask_value,
            scopes: self.scopes,
            created_at: self.created_at,
            last_used_at: self.last_used_at,
        }
    }
}

/// Secret keys of the environment that still work. Needs an admin of the project.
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
    let rows: Vec<SecretKeyRow> = sqlx::query_as(
        "SELECT id, label, mask_value, scopes, created_at, last_used_at
         FROM team_secret_keys WHERE team_id = $1 AND revoked_at IS NULL
         ORDER BY created_at DESC, id",
    )
    .bind(access.await?.0)
    .fetch_all(&accounts.pool)
    .await?;
    Ok(Json(rows.into_iter().map(|row| row.with(None)).collect()))
}

#[derive(Deserialize, ToSchema)]
pub struct CreateSecretKey {
    label: String,
    /// Default: `feature_flag:read`, for flag evaluation in server SDKs.
    scopes: Option<Vec<String>>,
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
    if reach.caller.key().is_some() {
        return Err(ApiError::Forbidden);
    }
    let label = clean_name("label", &input.label)?;
    let default = || vec!["feature_flag:read".to_owned()];
    let scopes = input.scopes.unwrap_or_else(default);
    check_scopes(&scopes, |scope| TEAM_KEY_SCOPES.contains(&scope))?;
    let key = random_token(TEAM_KEY_PREFIX);
    let mut db = accounts.pool.begin().await?;
    let row: SecretKeyRow = sqlx::query_as(
        "INSERT INTO team_secret_keys (team_id, label, secure_value, mask_value, scopes)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING id, label, mask_value, scopes, created_at, last_used_at",
    )
    .bind(team)
    .bind(label)
    .bind(key_hash(&key))
    .bind(mask(&key))
    .bind(scopes)
    .fetch_one(&mut *db)
    .await?;
    let entry = Entry {
        organization: reach.organization_id,
        team: Some(team),
        user: reach.caller.user_id,
        scope: "ProjectSecretAPIKey",
        item: row.id.to_string(),
        action: "created",
        detail: json!({ "scopes": row.scopes }),
    };
    record(&mut db, entry).await?;
    db.commit().await?;
    Ok((StatusCode::CREATED, Json(row.with(Some(key)))))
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
    if reach.caller.key().is_some() {
        return Err(ApiError::Forbidden);
    }
    let mut db = accounts.pool.begin().await?;
    // Kept as revoked, so that a second migration run does not bring it back.
    let revoked = sqlx::query(
        "UPDATE team_secret_keys SET revoked_at = now()
         WHERE id = $1 AND team_id = $2 AND revoked_at IS NULL",
    )
    .bind(key)
    .bind(team)
    .execute(&mut *db)
    .await?;
    if revoked.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let entry = Entry {
        organization: reach.organization_id,
        team: Some(team),
        user: reach.caller.user_id,
        scope: "ProjectSecretAPIKey",
        item: key.to_string(),
        action: "revoked",
        detail: json!({}),
    };
    record(&mut db, entry).await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
