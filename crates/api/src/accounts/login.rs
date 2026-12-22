//! First set-up, invites, login, logout and password reset.

use std::time::Duration;

use app_core::auth::Level;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::UserId;
use axum::Json;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use tokio::time::Instant;
use utoipa::ToSchema;
use uuid::Uuid;

use super::access::{Caller, Credential};
use super::activity::{record_for_user, record_in_organization};
use super::crypto::{random_token, sha256, totp_step};
use super::http::{self, Body, Client, Ids, SUCCESS, Service, Success};
use super::mail::{Mail, is_address};
use super::organizations::{insert_organization, may_reset};
use super::projects::insert_project;
use super::{Accounts, password};

/// A session ends after this time without use.
pub const SESSION_IDLE_DAYS: i32 = 14;
/// A session ends after this time in any case.
pub const SESSION_DAYS: i64 = 90;
/// What `Secrets` is told that it encrypts. The migration uses the same.
pub fn totp_purpose(user_id: i64) -> String {
    format!("totp:{user_id}")
}

/// Time to enter the second factor.
const PENDING_MINUTES: i32 = 10;
pub const RESET_MINUTES: i32 = 60;
/// Any number: held while the first user is made.
const SETUP_LOCK: i64 = 0x5e7;

/// Password hash as read before a check. The login fails if it changed since.
pub type Seen = Option<String>;

#[derive(sqlx::FromRow)]
struct LoginRow {
    id: i64,
    password_hash: Option<String>,
    has_2fa: bool,
}

pub fn clean_name(attr: &str, name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    let problem = if name.is_empty() {
        "This field may not be blank."
    } else if name.chars().count() > 200 {
        "Use at most 200 characters."
    } else if name.chars().any(char::is_control) {
        "Control characters are not allowed."
    } else {
        return Ok(name.to_owned());
    };
    Err(ApiError::invalid(attr, problem))
}

pub fn clean_email(attr: &str, email: &str) -> Result<String, ApiError> {
    let email = email.trim();
    if is_address(email) {
        Ok(email.to_owned())
    } else {
        Err(ApiError::invalid(attr, "Enter a valid e-mail address."))
    }
}

/// Locks the user first, as a password change does. So either the change sees
/// the new session and deletes it, or this sees the new password.
pub async fn create_session(
    db: &mut Transaction<'_, Postgres>,
    user_id: i64,
    seen: Option<&Seen>,
    verified: bool,
    headers: &HeaderMap,
) -> Result<Option<String>, sqlx::Error> {
    let Some(current) = lock_user(db, user_id).await? else {
        return Ok(None);
    };
    if seen.is_some_and(|seen| *seen != current) {
        return Ok(None);
    }
    let token = random_token("");
    let agent = headers.get(header::USER_AGENT);
    let agent = agent.and_then(|agent| agent.to_str().ok()).unwrap_or("");
    sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND expires_at < now()")
        .bind(user_id)
        .execute(&mut **db)
        .await?;
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, verified_at, user_agent, expires_at)
         VALUES ($1, $2, CASE WHEN $3 THEN now() END, $4, now() + make_interval(mins => $5))",
    )
    .bind(sha256(&token))
    .bind(user_id)
    .bind(verified)
    .bind(agent.chars().take(300).collect::<String>())
    .bind(if verified {
        SESSION_IDLE_DAYS * 24 * 60
    } else {
        PENDING_MINUTES
    })
    .execute(&mut **db)
    .await?;
    Ok(Some(token))
}

/// The password hash of an active user, who cannot change until the end of the
/// transaction.
async fn lock_user(db: &mut PgConnection, user_id: i64) -> Result<Option<Seen>, sqlx::Error> {
    let query = "SELECT password_hash FROM users WHERE id = $1 AND is_active FOR SHARE";
    let row: Option<(Seen,)> = sqlx::query_as(query)
        .bind(user_id)
        .fetch_optional(db)
        .await?;
    Ok(row.map(|(hash,)| hash))
}

impl Accounts {
    /// Answers with a new session cookie and ends the session that the browser
    /// had, so that nobody can prepare one for someone else.
    async fn signed_in_response(
        &self,
        headers: &HeaderMap,
        token: &str,
        body: impl IntoResponse,
    ) -> Result<Response, ApiError> {
        self.end_session_of(headers).await?;
        let cookie = [(header::SET_COOKIE, self.session_cookie(Some(token)))];
        Ok((cookie, body).into_response())
    }

    async fn end_session_of(&self, headers: &HeaderMap) -> Result<(), ApiError> {
        if let Some(old) = self.session_token(headers) {
            sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
                .bind(sha256(old))
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }

    /// The address as Postgres compares it. Other rules, such as those of Rust, would
    /// give some spellings of one account limits of their own.
    async fn account_of(&self, email: &str) -> Result<String, sqlx::Error> {
        // Postgres cannot store NUL, so there is no such account.
        let email = email.replace('\0', "\u{fffd}");
        let account = sqlx::query_scalar("SELECT lower($1)").bind(email);
        account.fetch_one(&self.pool).await
    }

    /// Does the same work whether or not the user exists.
    async fn check_login(
        &self,
        account: &str,
        password: String,
    ) -> Result<Option<(LoginRow, Seen)>, ApiError> {
        let row: Option<LoginRow> = sqlx::query_as(
            "SELECT id, password_hash, EXISTS (SELECT 1 FROM totp_devices
                 WHERE user_id = users.id AND confirmed_at IS NOT NULL) AS has_2fa
             FROM users WHERE lower(email) = $1 AND is_active",
        )
        .bind(account)
        .fetch_optional(&self.pool)
        .await?;
        let stored = row.as_ref().and_then(|row| row.password_hash.clone());
        let verified = self.hasher.verify(password, stored.clone()).await?;
        let Some(row) = row.filter(|_| verified.matches) else {
            return Ok(None);
        };
        let Some(new) = verified.replacement else {
            return Ok(Some((row, stored)));
        };
        let replaced =
            sqlx::query("UPDATE users SET password_hash = $1 WHERE id = $2 AND password_hash = $3");
        let replaced = replaced.bind(&new).bind(row.id).bind(&stored);
        let replaced = replaced.execute(&self.pool).await?.rows_affected() == 1;
        // If not, the password was changed in the meantime.
        Ok(replaced.then_some((row, Some(new))))
    }

    /// Whether someone who is signed in may accept an invite for `email`. Holds the
    /// user until the end of the transaction. A new password ends the sessions, so the
    /// session is checked again: whoever lost the account must not join with it.
    async fn may_join(
        &self,
        db: &mut PgConnection,
        caller: Caller,
        email: &str,
    ) -> Result<i64, ApiError> {
        let refuse = |code, detail: &str| ApiError::Invalid {
            code,
            detail: detail.into(),
            attr: None,
        };
        let Credential::Session(session) = caller.credential else {
            return Err(ApiError::Forbidden);
        };
        let user: Option<(bool, bool)> = sqlx::query_as(
            "SELECT lower(email) = lower($2), email_verified_at IS NOT NULL
             FROM users WHERE id = $1 AND is_active FOR UPDATE",
        )
        .bind(caller.user_id)
        .bind(email)
        .fetch_optional(&mut *db)
        .await?;
        let lives = "SELECT EXISTS (SELECT 1 FROM sessions WHERE token_hash = $1)";
        let lives: bool = sqlx::query_scalar(lives)
            .bind(session)
            .fetch_one(db)
            .await?;
        let (same, verified) = user.filter(|_| lives).ok_or(ApiError::NotAuthenticated)?;
        if !same {
            let detail = "This invite is for another e-mail address.";
            return Err(refuse("invalid_recipient", detail));
        }
        // Someone else can have made the account. Without mail nobody can show that an
        // address is theirs.
        if !verified && self.mailer.is_some() {
            let detail = "It is not certain that this e-mail address is yours. Sign out and ask \
                 for a new password: the link in the mail confirms it.";
            return Err(refuse("email_not_verified", detail));
        }
        Ok(caller.user_id)
    }

    /// Uses up a code. At most one of several requests with the same code gets
    /// `true`.
    pub async fn use_code(
        &self,
        db: &mut PgConnection,
        user_id: i64,
        code: &str,
    ) -> Result<bool, ApiError> {
        let code = code.trim();
        if code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit()) {
            let secret: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT encrypted_secret FROM totp_devices
                 WHERE user_id = $1 AND confirmed_at IS NOT NULL",
            )
            .bind(user_id)
            .fetch_optional(&mut *db)
            .await?;
            let Some(secret) = secret else {
                return Ok(false);
            };
            let secret = self.secrets.open(&totp_purpose(user_id), &secret);
            let secret = secret.map_err(ApiError::internal)?;
            let Some(step) = totp_step(&secret, code, Utc::now().timestamp()) else {
                return Ok(false);
            };
            let used = sqlx::query(
                "UPDATE totp_devices SET last_step = $2 WHERE user_id = $1 AND last_step < $2",
            );
            let used = used.bind(user_id).bind(step).execute(db).await?;
            return Ok(used.rows_affected() == 1);
        }
        let hash = self.secrets.code_hash(UserId(user_id), code);
        let used = sqlx::query("DELETE FROM backup_codes WHERE user_id = $1 AND code_hash = $2");
        let used = used.bind(user_id).bind(hash).execute(db).await?;
        Ok(used.rows_affected() > 0)
    }

    /// Makes a link that sets a new password. `shown_to` is the admin who gets it and
    /// the organisation where they may do that. Without one it is mailed to the user.
    pub async fn create_reset(
        &self,
        user_id: i64,
        shown_to: Option<(i64, Uuid)>,
    ) -> Result<String, sqlx::Error> {
        let token = random_token("");
        let data = match shown_to {
            Some((by, organization)) => LinkData::Shown { by, organization },
            None => LinkData::Mailed { mailed: true },
        };
        sqlx::query(
            "INSERT INTO one_time_tokens (token_hash, user_id, purpose, data, expires_at)
             VALUES ($1, $2, 'password_reset', $3, now() + make_interval(mins => $4))",
        )
        .bind(sha256(&token))
        .bind(user_id)
        .bind(sqlx::types::Json(data))
        .bind(RESET_MINUTES)
        .execute(&self.pool)
        .await?;
        Ok(token)
    }

    pub async fn mail_reset(&self, user_id: i64, email: String) -> Result<(), ApiError> {
        let Some(mailer) = &self.mailer else {
            return Ok(());
        };
        let site = &self.site;
        let token = self.create_reset(user_id, None).await?;
        let mail = Mail {
            to: email,
            subject: "Set a new password".into(),
            text: format!(
                "Open this link to set a new password:\n\n{site}/reset/{token}\n\n\
                 It works once, within an hour. If you did not ask for it, ignore this mail.\n"
            ),
        };
        let sent = mailer.send(mail).await;
        sent.map_err(|error| ApiError::Unavailable(error.to_string()))
    }
}

#[derive(Serialize, ToSchema)]
pub struct Preflight {
    /// False until there is a user. The first one manages the instance.
    initiated: bool,
    /// Anyone may make an account. Otherwise only the first one works without an
    /// invite.
    can_sign_up: bool,
    /// False: links for invites and new passwords are shown to an admin.
    email_service_available: bool,
}

/// What the login page needs to know.
#[utoipa::path(get, path = "/_preflight/", operation_id = "getPreflight", tag = "login",
    responses((status = 200, body = Preflight)))]
pub async fn preflight(Service(accounts): Service) -> Result<Json<Preflight>, ApiError> {
    let initiated = any_user(&accounts.pool).await?;
    Ok(Json(Preflight {
        initiated,
        can_sign_up: accounts.signup_enabled || !initiated,
        email_service_available: accounts.mailer.is_some(),
    }))
}

async fn any_user(db: impl sqlx::PgExecutor<'_>) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users)")
        .fetch_one(db)
        .await
}

#[derive(Deserialize, ToSchema)]
pub struct SignUp {
    email: String,
    #[serde(default)]
    name: String,
    password: String,
    organization_name: String,
    /// Default: `Default project`.
    project_name: Option<String>,
}

/// Creates a user with an organisation and a project. The first user also manages
/// the instance. After that it fails with 403, unless the server allows everyone
/// to sign up: others need an invite.
#[utoipa::path(post, path = "/api/signup/", operation_id = "signUp", tag = "login",
    request_body = SignUp,
    responses((status = 201, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn sign_up(
    Service(accounts): Service,
    Client(address): Client,
    headers: HeaderMap,
    Body(input): Body<SignUp>,
) -> Result<Response, ApiError> {
    accounts.check_foreign_origin(&headers)?;
    if !accounts.signup_enabled && any_user(&accounts.pool).await? {
        return Err(ApiError::Forbidden);
    }
    accounts.limits.login_address.check(address)?;
    let email = clean_email("email", &input.email)?;
    let name = optional_name(&input.name)?;
    let organization = clean_name("organization_name", &input.organization_name)?;
    let project = input.project_name.as_deref().unwrap_or("Default project");
    let project = clean_name("project_name", project)?;
    password::validate("password", &input.password, &email)?;
    let hash = accounts.hasher.hash(input.password).await?;

    let mut db = accounts.pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(SETUP_LOCK)
        .execute(&mut *db)
        .await?;
    let is_first = !any_user(&mut *db).await?;
    if !is_first && !accounts.signup_enabled {
        return Err(ApiError::Forbidden);
    }
    let user_id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO users (email, name, password_hash, is_instance_admin)
         VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(&email)
    .bind(&name)
    .bind(&hash)
    .bind(is_first)
    .fetch_optional(&mut *db)
    .await?;
    let user_id = user_id.ok_or_else(sign_in_first)?;
    let organization = insert_organization(&mut db, user_id, &organization).await?;
    insert_project(&mut db, user_id, organization, &project, false).await?;
    let token = create_session(&mut db, user_id, None, true, &headers).await?;
    db.commit().await?;
    let token = token.ok_or(ApiError::NotAuthenticated)?;
    let body = (StatusCode::CREATED, SUCCESS);
    accounts.signed_in_response(&headers, &token, body).await
}

fn optional_name(name: &str) -> Result<String, ApiError> {
    if name.trim().is_empty() {
        return Ok(String::new());
    }
    clean_name("name", name)
}

#[derive(sqlx::FromRow)]
struct InviteRow {
    organization_id: Uuid,
    organization_name: String,
    email: String,
    level: i16,
    has_account: bool,
}

#[derive(Serialize, ToSchema)]
pub struct InviteInfo {
    organization_name: String,
    target_email: String,
    /// The invited person has an account: they sign in first, then accept.
    has_account: bool,
}

/// Links that were sent by mail start like this. Only those prove that the
/// person reads the mail of the address.
pub const MAILED: &str = "m";

/// Shows who an invite is for.
#[utoipa::path(get, path = "/api/signup/{token}/", operation_id = "getInvite", tag = "login",
    params(("token" = String, Path, description = "From the invite link")),
    responses((status = 200, body = InviteInfo), (status = "4XX", body = ErrorBody)))]
pub async fn show_invite(
    Service(accounts): Service,
    Client(address): Client,
    Ids(token): Ids<String>,
) -> Result<Json<InviteInfo>, ApiError> {
    accounts.limits.login_address.check(address)?;
    let invite = find_invite(&accounts.pool, &token).await?;
    Ok(Json(InviteInfo {
        organization_name: invite.organization_name,
        target_email: invite.email,
        has_account: invite.has_account,
    }))
}

async fn find_invite(db: impl sqlx::PgExecutor<'_>, token: &str) -> Result<InviteRow, ApiError> {
    let invite = sqlx::query_as(
        "SELECT i.organization_id, o.name AS organization_name, i.email, i.level,
             EXISTS (SELECT 1 FROM users u WHERE lower(u.email) = lower(i.email)) AS has_account
         FROM organization_invites i JOIN organizations o ON o.id = i.organization_id
         WHERE i.token_hash = $1 AND i.expires_at > now()",
    );
    let invite = invite.bind(sha256(token)).fetch_optional(db).await?;
    invite.ok_or(ApiError::NotFound)
}

#[derive(Deserialize, ToSchema)]
pub struct AcceptInvite {
    /// Only for a new account.
    #[serde(default)]
    name: String,
    /// Needed for a new account. Someone who is signed in leaves it out.
    password: Option<String>,
}

/// Joins the organisation: with a new account, or with the account that is
/// signed in. An invite works once.
#[utoipa::path(post, path = "/api/signup/{token}/", operation_id = "acceptInvite", tag = "login",
    params(("token" = String, Path, description = "From the invite link")),
    request_body = AcceptInvite,
    responses((status = 201, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn accept_invite(
    Service(accounts): Service,
    Client(address): Client,
    Ids(token): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<AcceptInvite>,
) -> Result<Response, ApiError> {
    accounts.check_foreign_origin(&headers)?;
    accounts.limits.login_address.check(address)?;
    let invite = find_invite(&accounts.pool, &token).await?;
    let caller = match accounts.signed_in(&headers, true).await {
        Ok(caller) => Some(caller),
        Err(ApiError::NotAuthenticated) => None,
        Err(error) => return Err(error),
    };
    let new = match (&caller, input.password) {
        (Some(_), _) => None,
        (None, Some(password)) => {
            if invite.has_account {
                return Err(sign_in_first());
            }
            let name = optional_name(&input.name)?;
            password::validate("password", &password, &invite.email)?;
            Some((name, accounts.hasher.hash(password).await?))
        }
        (None, None) if invite.has_account => return Err(sign_in_first()),
        (None, None) => {
            return Err(ApiError::Invalid {
                code: "required",
                detail: "This field is required.".into(),
                attr: Some("password".into()),
            });
        }
    };

    let mut db = accounts.pool.begin().await?;
    let signed_in = match caller {
        Some(caller) => Some(accounts.may_join(&mut db, caller, &invite.email).await?),
        None => None,
    };
    // The second of two requests waits here and then finds nothing.
    let used = sqlx::query("DELETE FROM organization_invites WHERE token_hash = $1")
        .bind(sha256(&token))
        .execute(&mut *db)
        .await?;
    if used.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let mut session = None;
    let user_id = if let Some((name, hash)) = new {
        let user_id: Option<i64> = sqlx::query_scalar(
            "INSERT INTO users (email, name, password_hash, email_verified_at)
             VALUES ($1, $2, $3, CASE WHEN $4 THEN now() END)
             ON CONFLICT DO NOTHING RETURNING id",
        )
        .bind(&invite.email)
        .bind(name)
        .bind(hash)
        .bind(token.starts_with(MAILED))
        .fetch_optional(&mut *db)
        .await?;
        let user_id = user_id.ok_or_else(sign_in_first)?;
        session = create_session(&mut db, user_id, None, true, &headers).await?;
        user_id
    } else {
        signed_in.ok_or(ApiError::NotAuthenticated)?
    };
    let joined = sqlx::query(
        "INSERT INTO organization_members (organization_id, user_id, level)
         VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(invite.organization_id)
    .bind(user_id)
    .bind(invite.level)
    .execute(&mut *db)
    .await?;
    if joined.rows_affected() == 0 {
        return Err(ApiError::Conflict("You are already a member.".into()));
    }
    sqlx::query("UPDATE users SET last_organization_id = $1, last_team_id = NULL WHERE id = $2")
        .bind(invite.organization_id)
        .bind(user_id)
        .execute(&mut *db)
        .await?;
    let (id, kind) = (invite.organization_id, "OrganizationMembership");
    let detail = json!({ "level": invite.level });
    record_in_organization(&mut db, id, user_id, kind, user_id, "joined", detail).await?;
    db.commit().await?;
    let body = (StatusCode::CREATED, SUCCESS);
    match session {
        Some(token) => accounts.signed_in_response(&headers, &token, body).await,
        None => Ok(body.into_response()),
    }
}

fn sign_in_first() -> ApiError {
    ApiError::Invalid {
        code: "account_exists",
        detail: "There is an account with this e-mail address. Sign in first.".into(),
        attr: None,
    }
}

#[derive(Deserialize, ToSchema)]
pub struct Login {
    email: String,
    password: String,
}

/// Starts a session. Someone with a second factor gets 401 with the code
/// `2fa_required` and a cookie that only works for `/api/login/token/`.
#[utoipa::path(post, path = "/api/login/", operation_id = "login", tag = "login",
    request_body = Login,
    responses((status = 200, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn login(
    Service(accounts): Service,
    Client(address): Client,
    headers: HeaderMap,
    Body(input): Body<Login>,
) -> Result<Response, ApiError> {
    let start = Instant::now();
    accounts.check_foreign_origin(&headers)?;
    accounts.limits.login_address.check(address)?;
    let account = accounts.account_of(input.email.trim()).await?;
    let _turn = accounts.logins.start(&account)?;
    accounts.limits.login_account.check(&account, address)?;
    let user = accounts.check_login(&account, input.password).await?;
    let Some((user, seen)) = user else {
        return Err(login_failed(&accounts, start).await);
    };
    accounts.limits.login_account.refund(&account, address);
    accounts.limits.login_address.refund(address);
    let mut db = accounts.pool.begin().await?;
    let session = create_session(&mut db, user.id, Some(&seen), !user.has_2fa, &headers).await?;
    db.commit().await?;
    let Some(token) = session else {
        return Err(login_failed(&accounts, start).await);
    };
    if user.has_2fa {
        let detail = "2FA is required.";
        let body = http::error(StatusCode::UNAUTHORIZED, "2fa_required", detail);
        return accounts.signed_in_response(&headers, &token, body).await;
    }
    accounts.signed_in_response(&headers, &token, SUCCESS).await
}

/// Waits first, so that all failed logins take the same time.
async fn login_failed(accounts: &Accounts, start: Instant) -> ApiError {
    let step = accounts.failed_login_time;
    let mut end = start + step;
    // A login that took longer waits for the next step, not for its own time.
    while step > Duration::ZERO && end < Instant::now() {
        end += step;
    }
    tokio::time::sleep_until(end).await;
    ApiError::Invalid {
        code: "invalid_credentials",
        detail: "Invalid email or password.".into(),
        attr: None,
    }
}

#[derive(Deserialize, ToSchema)]
pub struct SecondFactor {
    /// Six digits from the app, or a backup code.
    token: String,
}

/// Second step of the login.
#[utoipa::path(post, path = "/api/login/token/", operation_id = "loginSecondFactor", tag = "login",
    request_body = SecondFactor,
    responses((status = 200, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn second_factor(
    Service(accounts): Service,
    headers: HeaderMap,
    Body(input): Body<SecondFactor>,
) -> Result<Response, ApiError> {
    accounts.check_origin(&headers)?;
    let pending = accounts.session_token(&headers);
    let pending = sha256(pending.ok_or(ApiError::NotAuthenticated)?);
    let user_id: Option<i64> = sqlx::query_scalar(
        "SELECT user_id FROM sessions
         WHERE token_hash = $1 AND verified_at IS NULL AND expires_at > now()",
    )
    .bind(&pending)
    .fetch_optional(&accounts.pool)
    .await?;
    let user_id = user_id.ok_or(ApiError::NotAuthenticated)?;
    accounts.limits.code.check(user_id)?;

    let mut db = accounts.pool.begin().await?;
    lock_user(&mut db, user_id)
        .await?
        .ok_or(ApiError::NotAuthenticated)?;
    let used = sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
        .bind(&pending)
        .execute(&mut *db)
        .await?;
    if used.rows_affected() == 0 {
        return Err(ApiError::NotAuthenticated);
    }
    if !accounts.use_code(&mut db, user_id, &input.token).await? {
        return Err(wrong_code());
    }
    let token = create_session(&mut db, user_id, None, true, &headers).await?;
    db.commit().await?;
    let token = token.ok_or(ApiError::NotAuthenticated)?;
    accounts.signed_in_response(&headers, &token, SUCCESS).await
}

pub fn wrong_code() -> ApiError {
    ApiError::Invalid {
        code: "2fa_invalid",
        detail: "This code is not valid, or was used already.".into(),
        attr: Some("token".into()),
    }
}

/// Ends the session. Also works without one.
#[utoipa::path(post, path = "/api/logout/", operation_id = "logout", tag = "login",
    responses((status = 200, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn logout(Service(accounts): Service, headers: HeaderMap) -> Result<Response, ApiError> {
    accounts.check_origin(&headers)?;
    accounts.end_session_of(&headers).await?;
    let cookie = [(header::SET_COOKIE, accounts.session_cookie(None))];
    Ok((cookie, SUCCESS).into_response())
}

#[derive(Deserialize, ToSchema)]
pub struct RequestReset {
    email: String,
}

/// Sends a link for a new password, if there is such a user. The answer is the
/// same for every address. Without a mail server an admin has to make the link.
#[utoipa::path(post, path = "/api/reset/", operation_id = "requestPasswordReset", tag = "login",
    request_body = RequestReset,
    responses((status = 200, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn request_reset(
    Service(accounts): Service,
    Client(address): Client,
    headers: HeaderMap,
    Body(input): Body<RequestReset>,
) -> Result<Json<Success>, ApiError> {
    accounts.check_foreign_origin(&headers)?;
    let email = clean_email("email", &input.email)?;
    accounts.limits.reset_address.check(address)?;
    let account = accounts.account_of(&email).await?;
    accounts.limits.reset_account.check(&account, address)?;
    let user: Option<(i64, String)> =
        sqlx::query_as("SELECT id, email FROM users WHERE lower(email) = $1 AND is_active")
            .bind(account)
            .fetch_optional(&accounts.pool)
            .await?;
    if let Some((user_id, email)) = user {
        // In the background, since sending takes time that the answer would show.
        tokio::spawn(async move {
            if let Err(error) = accounts.mail_reset(user_id, email).await {
                tracing::error!(%error, "a password reset was not sent");
            }
        });
    }
    Ok(SUCCESS)
}

#[derive(Deserialize, ToSchema)]
pub struct CompleteReset {
    /// From the link.
    token: String,
    password: String,
}

/// Who got the link.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum LinkData {
    /// An admin. The link works as long as they may do this.
    Shown { by: i64, organization: Uuid },
    /// The user, which proves that the address is theirs.
    Mailed { mailed: bool },
}

/// Sets a new password and ends all sessions of the user. The link works once. If the
/// address was never confirmed, API keys and the second factor are removed as well.
#[utoipa::path(post, path = "/api/reset/complete/", operation_id = "completePasswordReset",
    tag = "login", request_body = CompleteReset,
    responses((status = 200, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn complete_reset(
    Service(accounts): Service,
    Client(address): Client,
    headers: HeaderMap,
    Body(input): Body<CompleteReset>,
) -> Result<Json<Success>, ApiError> {
    accounts.check_foreign_origin(&headers)?;
    accounts.limits.reset_address.check(address)?;
    let token = sha256(&input.token);
    let user: Option<(i64, String)> = sqlx::query_as(
        "SELECT u.id, u.email FROM one_time_tokens t JOIN users u ON u.id = t.user_id
         WHERE t.token_hash = $1 AND t.purpose = 'password_reset' AND t.expires_at > now()
             AND u.is_active",
    )
    .bind(&token)
    .fetch_optional(&accounts.pool)
    .await?;
    let (user_id, email) = user.ok_or_else(invalid_link)?;
    password::validate("password", &input.password, &email)?;
    let hash = accounts.hasher.hash(input.password).await?;

    let mut db = accounts.pool.begin().await?;
    // The user first, or two links of one user could wait for each other.
    let is_verified: bool = sqlx::query_scalar(
        "SELECT email_verified_at IS NOT NULL FROM users WHERE id = $1 FOR UPDATE",
    )
    .bind(user_id)
    .fetch_one(&mut *db)
    .await?;
    let data: Option<serde_json::Value> =
        sqlx::query_scalar("DELETE FROM one_time_tokens WHERE token_hash = $1 RETURNING data")
            .bind(&token)
            .fetch_optional(&mut *db)
            .await?;
    let data: LinkData = data
        .and_then(|data| serde_json::from_value(data).ok())
        .ok_or_else(invalid_link)?;
    let still_allowed = match data {
        LinkData::Mailed { mailed } => mailed,
        LinkData::Shown { by, organization } => {
            may_reset(&mut db, organization, by, user_id).await?
        }
    };
    if !still_allowed {
        return Err(invalid_link());
    }
    if !is_verified {
        // Someone else may have made this account and still have a key for it.
        for query in [
            "DELETE FROM personal_api_keys WHERE user_id = $1",
            "DELETE FROM totp_devices WHERE user_id = $1",
            "DELETE FROM backup_codes WHERE user_id = $1",
        ] {
            sqlx::query(query).bind(user_id).execute(&mut *db).await?;
        }
    }
    set_password(&mut db, user_id, &hash, None).await?;
    if let LinkData::Mailed { .. } = data {
        sqlx::query("UPDATE users SET email_verified_at = now() WHERE id = $1")
            .bind(user_id)
            .execute(&mut *db)
            .await?;
    }
    db.commit().await?;
    Ok(SUCCESS)
}

fn invalid_link() -> ApiError {
    ApiError::Invalid {
        code: "invalid_token",
        detail: "This link is not valid any more. Ask for a new one.".into(),
        attr: Some("token".into()),
    }
}

/// Ends every session but `keep`, and every link for a new password.
pub async fn set_password(
    db: &mut PgConnection,
    user_id: i64,
    hash: &str,
    keep: Option<&[u8]>,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE users SET password_hash = $1 WHERE id = $2")
        .bind(hash)
        .bind(user_id)
        .execute(&mut *db)
        .await?;
    end_sessions(db, user_id, keep).await?;
    sqlx::query("DELETE FROM one_time_tokens WHERE user_id = $1 AND purpose = 'password_reset'")
        .bind(user_id)
        .execute(&mut *db)
        .await?;
    let item = user_id.to_string();
    record_for_user(db, user_id, "User", &item, "password_changed", None).await
}

pub async fn end_sessions(
    db: &mut PgConnection,
    user_id: i64,
    keep: Option<&[u8]>,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND token_hash IS DISTINCT FROM $2")
        .bind(user_id)
        .bind(keep)
        .execute(db)
        .await?;
    Ok(())
}

/// Whether `level` may be given by someone with `own`.
pub fn level_input(number: i16, own: Level) -> Result<Level, ApiError> {
    let level = match number {
        1 => Level::Member,
        8 => Level::Admin,
        15 => Level::Owner,
        _ => return Err(ApiError::invalid("level", "Use 1, 8 or 15.")),
    };
    if level > own {
        return Err(ApiError::Forbidden);
    }
    Ok(level)
}
