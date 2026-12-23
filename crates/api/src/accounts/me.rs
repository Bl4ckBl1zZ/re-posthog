//! The user's own account: profile, password, second factor, sessions.

use app_core::auth::Scope;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::UserId;
use axum::Json;
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use utoipa::ToSchema;
use uuid::Uuid;

use super::Accounts;
use super::access::{Caller, Credential, rules_of};
use super::crypto::{backup_code, base32, sha256, totp_step};
use super::http::{Body, Ids, SUCCESS, Service, Success};
use super::login::{
    CONFIRM_EMAIL, clean_name, end_sessions, invalid_link, remove_second_factor, set_password,
    totp_purpose, wrong_code,
};
use super::organizations::{Organization, OrganizationBasic};
use super::projects::EnvironmentBasic;

const BACKUP_CODES: usize = 10;
/// Name shown in the authenticator app.
const ISSUER: &str = "Analytics";
/// The web app's own settings of a user, as JSON text.
const MAX_SETTINGS: usize = 64 * 1024;

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct User {
    id: i64,
    uuid: Uuid,
    /// Same as `uuid`.
    distinct_id: Uuid,
    email: String,
    name: String,
    is_email_verified: bool,
    /// Manages the instance: may create organisations.
    is_staff: bool,
    has_password: bool,
    is_2fa_enabled: bool,
    date_joined: DateTime<Utc>,
    /// Kept for the web app.
    #[schema(value_type = Object)]
    settings: Value,
    /// The one opened last. Null without one, or if it asks for a second factor
    /// that the user does not have yet.
    #[sqlx(skip)]
    organization: Option<Organization>,
    /// Why `organization` is null, if a setting of it keeps the user out.
    #[sqlx(skip)]
    organization_refusal: Option<String>,
    /// The environment opened last.
    #[sqlx(skip)]
    team: Option<EnvironmentBasic>,
    #[sqlx(skip)]
    organizations: Vec<OrganizationBasic>,
}

/// `@me`, or the user's own uuid. Others are not found.
async fn check_self(accounts: &Accounts, caller: &Caller, id: &str) -> Result<(), ApiError> {
    if id == "@me" {
        return Ok(());
    }
    let id: Uuid = id.parse().map_err(|_| ApiError::NotFound)?;
    let same: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE uuid = $1 AND id = $2")
        .bind(id)
        .bind(caller.user_id)
        .fetch_optional(&accounts.pool)
        .await?;
    same.map(|_| ()).ok_or(ApiError::NotFound)
}

async fn session_of(
    accounts: &Accounts,
    headers: &HeaderMap,
    id: &str,
    write: bool,
) -> Result<(Caller, Vec<u8>), ApiError> {
    let caller = accounts.signed_in(headers, write).await?;
    check_self(accounts, &caller, id).await?;
    match caller.credential.clone() {
        Credential::Session(hash) => Ok((caller, hash)),
        Credential::Key(_) => Err(ApiError::Forbidden),
    }
}

impl Accounts {
    async fn user(&self, caller: Caller) -> Result<User, ApiError> {
        let mut user: User = sqlx::query_as(
            "SELECT id, uuid, uuid AS distinct_id, email, name,
                 email_verified_at IS NOT NULL AS is_email_verified,
                 is_instance_admin AS is_staff,
                 coalesce(password_hash NOT LIKE '!%', false) AS has_password,
                 $2::boolean AS is_2fa_enabled, created_at AS date_joined, settings
             FROM users WHERE id = $1",
        )
        .bind(caller.user_id)
        .bind(caller.has_2fa)
        .fetch_one(&self.pool)
        .await?;
        user.organizations = self.organizations_of(&caller).await?;
        if let Some(id) = self.current_organization(&caller).await? {
            user.organization = self.organization_details(&caller, id).await?;
            if let Some((level, rules)) = rules_of(&self.pool, &caller, id).await?
                && let Err(ApiError::Refused(reason)) = rules.check(&caller, level)
            {
                user.organization_refusal = Some(reason.into());
            }
        }
        user.team = self.current_environment(&caller).await?;
        Ok(user)
    }

    /// Asks someone who is signed in for the password again, so that a session
    /// alone is not enough to take over the account. Returns the hash that was checked.
    async fn confirm_password(
        &self,
        user_id: i64,
        password: String,
    ) -> Result<Option<String>, ApiError> {
        self.limits.confirm.check(user_id)?;
        let stored = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1");
        let stored: Option<String> = stored.bind(user_id).fetch_one(&self.pool).await?;
        let checked = self.hasher.verify(password, stored.clone(), None).await?;
        if checked.matches {
            self.limits.confirm.refund(user_id);
            return Ok(stored);
        }
        Err(wrong_password())
    }

    async fn replace_backup_codes(
        &self,
        db: &mut sqlx::PgConnection,
        user_id: i64,
    ) -> Result<Vec<String>, sqlx::Error> {
        let codes: Vec<String> = (0..BACKUP_CODES).map(|_| backup_code()).collect();
        let hash = |code: &String| self.secrets.code_hash(UserId(user_id), code);
        let hashes: Vec<String> = codes.iter().map(hash).collect();
        sqlx::query("DELETE FROM backup_codes WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *db)
            .await?;
        sqlx::query("INSERT INTO backup_codes (user_id, code_hash) SELECT $1, unnest($2::text[])")
            .bind(user_id)
            .bind(hashes)
            .execute(db)
            .await?;
        Ok(codes)
    }
}

fn wrong_password() -> ApiError {
    ApiError::Invalid {
        code: "invalid_password",
        detail: "Your current password was incorrect.".into(),
        attr: Some("current_password".into()),
    }
}

/// The caller. With an API key it needs `user:read`, and the lists only have
/// what the key may access.
#[utoipa::path(get, path = "/api/users/{user}/", operation_id = "getUser", tag = "users",
    params(("user" = String, Path, description = "`@me`")),
    responses((status = 200, body = User), (status = "4XX", body = ErrorBody)))]
pub async fn get_me(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<User>, ApiError> {
    let caller = accounts.caller(&headers, Scope::read("user")).await?;
    check_self(&accounts, &caller, &id).await?;
    accounts.user(caller).await.map(Json)
}

#[derive(Deserialize, ToSchema)]
pub struct UpdateUser {
    name: Option<String>,
    /// The new password. Needs `current_password`, and ends all other sessions.
    password: Option<String>,
    current_password: Option<String>,
    set_current_organization: Option<Uuid>,
    /// Id of an environment.
    set_current_team: Option<i64>,
    /// Merged into the settings. A null removes a setting.
    #[schema(value_type = Option<Object>)]
    settings: Option<Map<String, Value>>,
}

/// Changes only what is sent. Needs a session.
#[utoipa::path(patch, path = "/api/users/{user}/", operation_id = "updateUser", tag = "users",
    params(("user" = String, Path, description = "`@me`")),
    request_body = UpdateUser,
    responses((status = 200, body = User), (status = "4XX", body = ErrorBody)))]
pub async fn update_me(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<UpdateUser>,
) -> Result<Json<User>, ApiError> {
    let (mut caller, session) = session_of(&accounts, &headers, &id, true).await?;
    let user_id = caller.user_id;
    let name = input.name.map(|name| clean_name("name", &name));
    let name = name.transpose()?;
    let unknown = |attr: &str| ApiError::Invalid {
        code: "does_not_exist",
        detail: "This does not exist.".into(),
        attr: Some(attr.to_owned()),
    };
    if let Some(id) = input.set_current_organization {
        let all = accounts.organizations_of(&caller).await?;
        if !all.iter().any(|organization| organization.id == id) {
            return Err(unknown("set_current_organization"));
        }
    }
    let team = match input.set_current_team {
        Some(id) => {
            let team = accounts.environment_of(&caller, id).await?;
            Some(team.ok_or_else(|| unknown("set_current_team"))?)
        }
        None => None,
    };
    let organization = team.as_ref().map(|team| team.organization);
    let organization = organization.or(input.set_current_organization);
    let change = match input.password {
        Some(new) => {
            let current = input.current_password.unwrap_or_default();
            let checked = accounts.confirm_password(user_id, current.clone()).await?;
            let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
                .bind(user_id)
                .fetch_one(&accounts.pool)
                .await?;
            app_core::password::validate("password", &new, &email)?;
            accounts.limits.changes.check(user_id)?;
            Some((current, checked, accounts.hasher.hash(new).await?))
        }
        None => None,
    };

    let team = team.map(|team| team.id);
    let mut own = accounts.change_own(&mut caller, team).await?;
    if organization.is_some_and(|id| !own.organizations.contains(&id)) {
        return Err(unknown("set_current_organization"));
    }
    let (mut settings, stored): (Value, Option<String>) =
        sqlx::query_as("SELECT settings, password_hash FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_one(&mut *own.db)
            .await?;
    // A reset in the meantime counts more than this change. A login may also have stored
    // the same password in a new format.
    if let Some((password, checked, _)) = &change
        && *checked != stored
    {
        let again = accounts.hasher.verify(password.clone(), stored, None);
        if !again.await?.matches {
            return Err(wrong_password());
        }
    }
    if let Some(changes) = input.settings {
        merge(&mut settings, changes);
        let text = settings.to_string();
        // Postgres cannot store NUL in jsonb.
        if text.len() > MAX_SETTINGS || text.contains("\\u0000") {
            let detail = "This is too large or has invalid text.";
            return Err(ApiError::invalid("settings", detail));
        }
    }
    sqlx::query(
        "UPDATE users SET name = coalesce($2, name), settings = $3,
             last_organization_id = coalesce($4, last_organization_id),
             last_team_id = CASE WHEN $4 IS NULL THEN last_team_id ELSE $5 END
         WHERE id = $1",
    )
    .bind(user_id)
    .bind(name)
    .bind(settings)
    .bind(organization)
    .bind(team)
    .execute(&mut *own.db)
    .await?;
    let is_new = change.is_some();
    if let Some((_, _, hash)) = change {
        let detail = json!({});
        set_password(&mut own, &hash, Some(&session), "password_changed", detail).await?;
    }
    own.db.commit().await?;
    if is_new {
        accounts.forget_places(user_id).await?;
    }
    let caller = accounts.signed_in(&headers, true).await?;
    accounts.user(caller).await.map(Json)
}

/// Replaces top-level keys. A null removes one.
pub fn merge(target: &mut Value, changes: Map<String, Value>) {
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    if let Value::Object(target) = target {
        for (key, value) in changes {
            if value.is_null() {
                target.remove(&key);
            } else {
                target.insert(key, value);
            }
        }
    }
}

/// Sends a link that confirms the address. Does nothing if it is confirmed.
#[utoipa::path(post, path = "/api/users/{user}/request_email_verification/",
    operation_id = "requestEmailVerification", tag = "users",
    params(("user" = String, Path, description = "`@me`")),
    responses((status = 200, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn request_email_verification(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<Success>, ApiError> {
    let (mut caller, _) = session_of(&accounts, &headers, &id, true).await?;
    if accounts.mailer.is_none() {
        return Err(ApiError::Invalid {
            code: "email_not_available",
            detail: "This server cannot send mail.".into(),
            attr: None,
        });
    }
    accounts.limits.confirm_mail.check(caller.user_id)?;
    accounts.limits.mail.check(caller.user_id)?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    let email = "SELECT email FROM users WHERE id = $1 AND email_verified_at IS NULL";
    let email: Option<String> = sqlx::query_scalar(email)
        .bind(own.user_id)
        .fetch_optional(&mut *own.db)
        .await?;
    own.db.commit().await?;
    if let Some(email) = email {
        accounts.mail_confirmation(caller.user_id, email).await?;
    }
    Ok(SUCCESS)
}

#[derive(Deserialize, ToSchema)]
pub struct VerifyEmail {
    /// From the link.
    token: String,
}

/// Confirms the address. The user of the link has to be signed in.
#[utoipa::path(post, path = "/api/users/{user}/verify_email/",
    operation_id = "verifyEmail", tag = "users",
    params(("user" = String, Path, description = "`@me`")),
    request_body = VerifyEmail,
    responses((status = 200, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn verify_email(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<VerifyEmail>,
) -> Result<Json<Success>, ApiError> {
    let (mut caller, _) = session_of(&accounts, &headers, &id, true).await?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    let used = sqlx::query(
        "DELETE FROM one_time_tokens
         WHERE token_hash = $1 AND user_id = $2 AND purpose = $3 AND expires_at > now()",
    )
    .bind(sha256(&input.token))
    .bind(own.user_id)
    .bind(CONFIRM_EMAIL.name)
    .execute(&mut *own.db)
    .await?;
    if used.rows_affected() == 0 {
        return Err(invalid_link());
    }
    sqlx::query(
        "UPDATE users SET email_verified_at = coalesce(email_verified_at, now()) WHERE id = $1",
    )
    .bind(own.user_id)
    .execute(&mut *own.db)
    .await?;
    own.record("User", caller.user_id, "email_confirmed", json!({}))
        .await?;
    own.db.commit().await?;
    Ok(SUCCESS)
}

#[derive(Serialize, ToSchema)]
pub struct TwoFactorStatus {
    is_enabled: bool,
    backup_codes_remaining: i64,
}

#[utoipa::path(get, path = "/api/users/{user}/two_factor_status/",
    operation_id = "getTwoFactorStatus", tag = "users",
    params(("user" = String, Path, description = "`@me`")),
    responses((status = 200, body = TwoFactorStatus), (status = "4XX", body = ErrorBody)))]
pub async fn two_factor_status(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<TwoFactorStatus>, ApiError> {
    let (caller, _) = session_of(&accounts, &headers, &id, false).await?;
    let left = sqlx::query_scalar("SELECT count(*) FROM backup_codes WHERE user_id = $1");
    let left = left.bind(caller.user_id).fetch_one(&accounts.pool).await?;
    Ok(Json(TwoFactorStatus {
        is_enabled: caller.has_2fa,
        backup_codes_remaining: left,
    }))
}

#[derive(Deserialize, ToSchema)]
pub struct ConfirmPassword {
    current_password: String,
}

#[derive(Serialize, ToSchema)]
pub struct TwoFactorSetup {
    /// To type into the app, in base32.
    secret: String,
    /// To show as a QR code.
    otpauth_url: String,
}

/// Makes a secret for an authenticator app. It counts once a code was sent to
/// `two_factor_validate`. Needs a confirmed address, if the server can send mail.
#[utoipa::path(post, path = "/api/users/{user}/two_factor_start_setup/",
    operation_id = "startTwoFactorSetup", tag = "users",
    params(("user" = String, Path, description = "`@me`")),
    request_body = ConfirmPassword,
    responses((status = 200, body = TwoFactorSetup), (status = "4XX", body = ErrorBody)))]
pub async fn two_factor_start(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<ConfirmPassword>,
) -> Result<Json<TwoFactorSetup>, ApiError> {
    let (mut caller, _) = session_of(&accounts, &headers, &id, true).await?;
    let user_id = caller.user_id;
    let confirmed = accounts.confirm_password(user_id, input.current_password);
    confirmed.await?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    let (email, confirmed): (String, bool) =
        sqlx::query_as("SELECT email, email_verified_at IS NOT NULL FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_one(&mut *own.db)
            .await?;
    accounts.needs_confirmed(confirmed)?;
    let secret: [u8; 20] = rand::random();
    let stored = sqlx::query(
        "INSERT INTO totp_devices (user_id, encrypted_secret) VALUES ($1, $2)
         ON CONFLICT (user_id) DO UPDATE SET encrypted_secret = $2, last_step = -1
             WHERE totp_devices.confirmed_at IS NULL",
    )
    .bind(user_id)
    .bind(accounts.secrets.seal(&totp_purpose(user_id), &secret))
    .execute(&mut *own.db)
    .await?;
    if stored.rows_affected() == 0 {
        let detail = "Two-factor authentication is on. Turn it off first.";
        return Err(ApiError::Conflict(detail.into()));
    }
    own.db.commit().await?;
    let secret = base32(&secret);
    let account = encode(&email);
    Ok(Json(TwoFactorSetup {
        otpauth_url: format!("otpauth://totp/{ISSUER}:{account}?secret={secret}&issuer={ISSUER}"),
        secret,
    }))
}

/// Percent-encodes everything that is not a letter, a digit or `-._`.
fn encode(text: &str) -> String {
    let encode = |byte: u8| match byte {
        b'-' | b'.' | b'_' => char::from(byte).to_string(),
        byte if byte.is_ascii_alphanumeric() => char::from(byte).to_string(),
        byte => format!("%{byte:02X}"),
    };
    text.bytes().map(encode).collect()
}

#[derive(Deserialize, ToSchema)]
pub struct TotpCode {
    /// Six digits from the app.
    token: String,
}

#[derive(Serialize, ToSchema)]
pub struct BackupCodes {
    /// Each works once in place of a code from the app. Shown only now.
    backup_codes: Vec<String>,
}

/// Turns the second factor on and ends all other sessions.
#[utoipa::path(post, path = "/api/users/{user}/two_factor_validate/",
    operation_id = "finishTwoFactorSetup", tag = "users",
    params(("user" = String, Path, description = "`@me`")),
    request_body = TotpCode,
    responses((status = 200, body = BackupCodes), (status = "4XX", body = ErrorBody)))]
pub async fn two_factor_validate(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<TotpCode>,
) -> Result<Json<BackupCodes>, ApiError> {
    let (mut caller, session) = session_of(&accounts, &headers, &id, true).await?;
    let user_id = caller.user_id;
    accounts.limits.confirm.check(user_id)?;
    let sealed: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT encrypted_secret FROM totp_devices WHERE user_id = $1 AND confirmed_at IS NULL",
    )
    .bind(user_id)
    .fetch_optional(&accounts.pool)
    .await?;
    let sealed = sealed.ok_or_else(|| ApiError::Invalid {
        code: "setup_expired",
        detail: "Start the setup again.".into(),
        attr: None,
    })?;
    let secret = accounts.secrets.open(&totp_purpose(user_id), &sealed);
    let secret = secret.map_err(ApiError::internal)?;
    let step = totp_step(&secret, input.token.trim(), Utc::now().timestamp());
    let step = step.ok_or_else(|| wrong_code("token"))?;

    accounts.limits.confirm.refund(user_id);

    let mut own = accounts.change_own(&mut caller, None).await?;
    let confirmed = sqlx::query(
        "UPDATE totp_devices SET confirmed_at = now(), last_step = $3
         WHERE user_id = $1 AND confirmed_at IS NULL AND encrypted_secret = $2",
    )
    .bind(user_id)
    .bind(sealed)
    .bind(step)
    .execute(&mut *own.db)
    .await?;
    if confirmed.rows_affected() == 0 {
        return Err(wrong_code("token"));
    }
    let backup_codes = accounts.replace_backup_codes(&mut own.db, user_id).await?;
    end_sessions(&mut own.db, user_id, Some(&session)).await?;
    own.record("User", user_id, "two_factor_enabled", json!({}))
        .await?;
    own.db.commit().await?;
    accounts.forget_places(user_id).await?;
    Ok(Json(BackupCodes { backup_codes }))
}

/// Makes new backup codes. The old ones stop working.
#[utoipa::path(post, path = "/api/users/{user}/two_factor_backup_codes/",
    operation_id = "createBackupCodes", tag = "users",
    params(("user" = String, Path, description = "`@me`")),
    request_body = ConfirmPassword,
    responses((status = 200, body = BackupCodes), (status = "4XX", body = ErrorBody)))]
pub async fn two_factor_backup_codes(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<ConfirmPassword>,
) -> Result<Json<BackupCodes>, ApiError> {
    let (mut caller, _) = session_of(&accounts, &headers, &id, true).await?;
    let user_id = caller.user_id;
    let confirmed = accounts.confirm_password(user_id, input.current_password);
    confirmed.await?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    let device: Option<i64> = sqlx::query_scalar(
        "SELECT user_id FROM totp_devices
         WHERE user_id = $1 AND confirmed_at IS NOT NULL",
    )
    .bind(user_id)
    .fetch_optional(&mut *own.db)
    .await?;
    if device.is_none() {
        return Err(ApiError::Invalid {
            code: "2fa_not_enabled",
            detail: "Turn on two-factor authentication first.".into(),
            attr: None,
        });
    }
    let backup_codes = accounts.replace_backup_codes(&mut own.db, user_id).await?;
    own.record("User", user_id, "backup_codes_replaced", json!({}))
        .await?;
    own.db.commit().await?;
    Ok(Json(BackupCodes { backup_codes }))
}

/// Turns the second factor off, unless an organisation of the user requires it.
#[utoipa::path(post, path = "/api/users/{user}/two_factor_disable/",
    operation_id = "disableTwoFactor", tag = "users",
    params(("user" = String, Path, description = "`@me`")),
    request_body = ConfirmPassword,
    responses((status = 200, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn two_factor_disable(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<ConfirmPassword>,
) -> Result<Json<Success>, ApiError> {
    let (mut caller, _) = session_of(&accounts, &headers, &id, true).await?;
    let user_id = caller.user_id;
    let confirmed = accounts.confirm_password(user_id, input.current_password);
    confirmed.await?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    let required: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM organization_members m
             JOIN organizations o ON o.id = m.organization_id
             WHERE m.user_id = $1 AND o.enforce_2fa
                 AND o.deletion_requested_at IS NULL)",
    )
    .bind(user_id)
    .fetch_one(&mut *own.db)
    .await?;
    if required {
        let detail = "One of your organizations requires two-factor authentication.";
        return Err(ApiError::Conflict(detail.into()));
    }
    remove_second_factor(&mut own.db, user_id).await?;
    own.record("User", user_id, "two_factor_disabled", json!({}))
        .await?;
    own.db.commit().await?;
    Ok(SUCCESS)
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Session {
    /// The hash of a random token. It cannot be used to sign in.
    id: String,
    user_agent: String,
    created_at: DateTime<Utc>,
    /// Correct to a few minutes.
    last_seen_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    is_current: bool,
}

/// Where the user is signed in.
#[utoipa::path(get, path = "/api/users/{user}/login_sessions/", operation_id = "listSessions",
    tag = "users", params(("user" = String, Path, description = "`@me`")),
    responses((status = 200, body = Vec<Session>), (status = "4XX", body = ErrorBody)))]
pub async fn list_sessions(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<Vec<Session>>, ApiError> {
    let (caller, current) = session_of(&accounts, &headers, &id, false).await?;
    let sessions = sqlx::query_as(
        "SELECT encode(token_hash, 'hex') AS id, user_agent, created_at, last_seen_at,
             expires_at, token_hash = $2 AS is_current
         FROM sessions
         WHERE user_id = $1 AND verified_at IS NOT NULL AND expires_at > now()
         ORDER BY last_seen_at DESC, created_at DESC",
    )
    .bind(caller.user_id)
    .bind(current)
    .fetch_all(&accounts.pool)
    .await?;
    Ok(Json(sessions))
}

/// Signs one browser out.
#[utoipa::path(delete, path = "/api/users/{user}/login_sessions/{session}/",
    operation_id = "endSession", tag = "users",
    params(("user" = String, Path, description = "`@me`"), ("session" = String, Path)),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn end_session(
    Service(accounts): Service,
    Ids((id, session)): Ids<(String, String)>,
    headers: HeaderMap,
) -> Result<axum::http::StatusCode, ApiError> {
    let (mut caller, _) = session_of(&accounts, &headers, &id, true).await?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    let ended = sqlx::query(
        "DELETE FROM sessions WHERE user_id = $1 AND encode(token_hash, 'hex') = lower($2)",
    )
    .bind(caller.user_id)
    .bind(session)
    .execute(&mut *own.db)
    .await?;
    if ended.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    own.db.commit().await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// Signs out everywhere else.
#[utoipa::path(post, path = "/api/users/{user}/login_sessions/revoke_others/",
    operation_id = "endOtherSessions", tag = "users",
    params(("user" = String, Path, description = "`@me`")),
    responses((status = 200, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn end_other_sessions(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<Success>, ApiError> {
    let (mut caller, current) = session_of(&accounts, &headers, &id, true).await?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    end_sessions(&mut own.db, caller.user_id, Some(&current)).await?;
    own.db.commit().await?;
    Ok(SUCCESS)
}
