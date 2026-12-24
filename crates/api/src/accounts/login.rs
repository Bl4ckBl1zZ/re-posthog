//! First set-up, invites, login, logout and password reset.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use app_core::auth::Level;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::UserId;
use axum::Json;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use super::Accounts;
use super::activity::record_in_organization;
use super::change::{Hold, Own, hold_caller, lock_organization};
use super::crypto::{random_token, sha256, totp_step};
use super::http::{self, Client, Form, Ids, SUCCESS, Service, Success};
use super::limits::{Place, Shared, place};
use super::mail::{Mail, is_address};
use super::organizations::{
    check_other_owner, end_membership, insert_organization, may_reset, member_level, person_name,
};
use super::projects::insert_project;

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
/// Of a link that works once.
pub struct Purpose {
    pub name: &'static str,
    minutes: i32,
}
pub const PASSWORD_RESET: Purpose = Purpose {
    name: "password_reset",
    minutes: 60,
};
pub const CONFIRM_EMAIL: Purpose = Purpose {
    name: "confirm_email",
    minutes: 24 * 60,
};
/// Sent to the new address, which is in the data.
pub const CHANGE_EMAIL: Purpose = Purpose {
    name: "change_email",
    minutes: 24 * 60,
};
/// A failed login takes at least this long, so that the kind of stored hash, or that
/// there is none, cannot be measured.
const FAILED_LOGIN: Duration = Duration::from_secs(1);
/// How long a login waits first, when an account gets too many of them.
const SLOWED_DOWN: Duration = Duration::from_secs(5);
/// Any number: held while the first user is made, or one who manages the instance goes.
pub const SETUP_LOCK: i64 = 0x5e7;

/// Password hash as read before a check. The login fails if it changed since.
pub type Seen = Option<String>;

#[derive(sqlx::FromRow)]
struct LoginRow {
    id: i64,
    password_hash: Option<String>,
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
/// the new session and deletes it, or this sees the new password. The second factor can
/// also have been turned on since the caller looked: `used_2fa` says whether a code was
/// checked. Without one the session of someone who needs it only waits for the code.
pub async fn create_session(
    db: &mut Transaction<'_, Postgres>,
    user_id: i64,
    seen: Option<&Seen>,
    used_2fa: bool,
    headers: &HeaderMap,
) -> Result<Option<NewSession>, sqlx::Error> {
    let Some(current) = lock_user(db, user_id).await? else {
        return Ok(None);
    };
    if seen.is_some_and(|seen| *seen != current) {
        return Ok(None);
    }
    let needs_code: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM totp_devices
             WHERE user_id = $1 AND confirmed_at IS NOT NULL)",
    )
    .bind(user_id)
    .fetch_one(&mut **db)
    .await?;
    let verified = used_2fa || !needs_code;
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
    Ok(Some(NewSession { token, verified }))
}

pub struct NewSession {
    token: String,
    /// False: it only works for the second step of the login.
    verified: bool,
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
        (address, method): (IpAddr, &str),
        body: impl IntoResponse,
    ) -> Result<Response, ApiError> {
        self.end_session_of(headers).await?;
        // Not in the transaction of the login: that holds the user, as another login of the
        // same moment does, and both would wait for each other here.
        sqlx::query(
            "WITH new AS (
                 UPDATE sessions SET address = $2, method = $3 WHERE token_hash = $1
                 RETURNING user_id, verified_at)
             UPDATE users SET last_login_at = now() FROM new
             WHERE users.id = new.user_id AND new.verified_at IS NOT NULL",
        )
        .bind(sha256(token))
        .bind(address.to_string())
        .bind(method)
        .execute(&self.pool)
        .await?;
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
        // For an unknown account the hash of another user, always the same one: from its
        // format the time follows. See `Hasher::verify`.
        let other: Option<String> = sqlx::query_scalar(
            "SELECT password_hash FROM users
             WHERE id > mod(abs(hashtextextended($1, $2)::numeric), (SELECT max(id) FROM users))
                 AND password_hash NOT LIKE '!%'
             ORDER BY id LIMIT 1",
        )
        .bind(account)
        .bind(self.seed)
        .fetch_optional(&self.pool)
        .await?;
        // Twice if a login from elsewhere replaced an old hash at the same time.
        for _ in 0..2 {
            let row: Option<LoginRow> = sqlx::query_as(
                "SELECT id, password_hash FROM users WHERE lower(email) = $1 AND is_active",
            )
            .bind(account)
            .fetch_optional(&self.pool)
            .await?;
            let stored = row.as_ref().and_then(|row| row.password_hash.clone());
            let verified = self
                .hasher
                .verify(password.clone(), stored.clone(), other.clone());
            let verified = verified.await?;
            let Some(row) = row.filter(|_| verified.matches) else {
                return Ok(None);
            };
            let Some(new) = verified.replacement else {
                return Ok(Some((row, stored)));
            };
            let replaced = sqlx::query(
                "UPDATE users SET password_hash = $1 WHERE id = $2 AND password_hash = $3",
            );
            let replaced = replaced.bind(&new).bind(row.id).bind(&stored);
            if replaced.execute(&self.pool).await?.rows_affected() == 1 {
                return Ok(Some((row, Some(new))));
            }
        }
        Ok(None)
    }

    /// Whether someone who is signed in may accept an invite for `email`.
    pub async fn may_join(
        &self,
        db: &mut PgConnection,
        user_id: i64,
        email: &str,
    ) -> Result<(), ApiError> {
        let (same, confirmed): (bool, bool) = sqlx::query_as(
            "SELECT lower(email) = lower($2), email_verified_at IS NOT NULL
             FROM users WHERE id = $1",
        )
        .bind(user_id)
        .bind(email)
        .fetch_one(db)
        .await?;
        if !same {
            return Err(ApiError::Invalid {
                code: "invalid_recipient",
                detail: "This invite is for another e-mail address.".into(),
                attr: None,
            });
        }
        self.needs_confirmed(confirmed)
    }

    /// Someone else can have made the account. Without mail nobody can show that an
    /// address is theirs.
    pub fn needs_confirmed(&self, confirmed: bool) -> Result<(), ApiError> {
        if confirmed || self.mailer.is_none() {
            return Ok(());
        }
        Err(ApiError::Invalid {
            code: "email_not_verified",
            detail: "Confirm your e-mail address first, with the link that we send you.".into(),
            attr: None,
        })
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

    /// Sends a link for a new password that `create_link` made.
    pub async fn mail_reset(&self, email: String, token: &str) -> Result<(), ApiError> {
        let site = &self.site;
        let text = format!(
            "Open this link to set a new password:\n\n{site}/reset/{token}\n\n\
             It works once, within an hour. If you did not ask for it, ignore this mail.\n"
        );
        self.mail(email, "Set a new password", text).await
    }

    pub async fn mail(&self, to: String, subject: &str, text: String) -> Result<(), ApiError> {
        let Some(mailer) = &self.mailer else {
            return Ok(());
        };
        let subject = subject.into();
        let sent = mailer
            .send(Mail {
                to,
                subject,
                text,
                html: None,
            })
            .await;
        sent.map_err(|error| ApiError::Unavailable(error.to_string()))
    }

    /// The link only counts for someone who is signed in as this user. Otherwise a
    /// person who gets it unasked could confirm an account that someone else has made.
    pub async fn mail_confirmation(&self, user_id: i64, email: String) -> Result<(), ApiError> {
        let token = create_link(&self.pool, user_id, CONFIRM_EMAIL, &json!({})).await?;
        let site = &self.site;
        let text = format!(
            "Open this link to confirm your e-mail address:\n\n{site}/verify_email/{token}\n\n\
             It works once, within a day. If you have no account there, ignore this mail.\n"
        );
        self.mail(email, "Confirm your e-mail address", text).await
    }

    /// The code of a second factor, for a request that knows the password or a link.
    async fn check_code(
        &self,
        db: &mut PgConnection,
        user_id: i64,
        account: &str,
        address: IpAddr,
        code: &str,
    ) -> Result<bool, ApiError> {
        let shared = self.limits.code.check(account, address)?;
        // Backup codes are too long to guess. They stay usable whatever others do.
        let can_be_guessed = code.trim().len() <= 6;
        if shared == Shared::Busy && can_be_guessed {
            return Err(ApiError::TooManyRequests);
        }
        let is_right = self.use_code(db, user_id, code).await?;
        if is_right {
            self.limits.code.refund(account, address);
        }
        Ok(is_right)
    }

    fn is_known(&self, account: &str, address: IpAddr) -> bool {
        self.known.contains_key(&place(account, address))
    }

    /// Where someone signed in before may be the place of whoever stole the password.
    pub async fn forget_places(&self, user_id: i64) -> Result<(), ApiError> {
        let account: String = sqlx::query_scalar("SELECT lower(email) FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_one(&self.pool)
            .await?;
        self.forget_places_of(account)
    }

    /// `account`: the address as `account_of` gives it.
    pub fn forget_places_of(&self, account: String) -> Result<(), ApiError> {
        let same = move |place: &Place, (): &()| place.0 == account;
        let forgotten = self.known.invalidate_entries_if(same);
        forgotten.map(|_| ()).map_err(ApiError::internal)
    }
}

/// Makes the secret of a link that works once.
pub async fn create_link(
    db: impl sqlx::PgExecutor<'_>,
    user_id: i64,
    purpose: Purpose,
    data: &impl Serialize,
) -> Result<String, ApiError> {
    let token = random_token("");
    sqlx::query(
        "INSERT INTO one_time_tokens (token_hash, user_id, purpose, data, expires_at)
         VALUES ($1, $2, $3, $4, now() + make_interval(mins => $5))",
    )
    .bind(sha256(&token))
    .bind(user_id)
    .bind(purpose.name)
    .bind(serde_json::to_value(data).map_err(ApiError::internal)?)
    .bind(purpose.minutes)
    .execute(db)
    .await?;
    Ok(token)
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

/// Creates a user with an organisation and a project, and sends a link to confirm the
/// address if there is a mail server. The first user also manages
/// the instance. After that it fails with 403, unless the server allows everyone
/// to sign up: others need an invite.
#[utoipa::path(post, path = "/api/signup/", operation_id = "signUp", tag = "login",
    request_body = SignUp,
    responses((status = 201, body = Success), (status = "4XX", body = ErrorBody)))]
pub async fn sign_up(
    Service(accounts): Service,
    Client(address): Client,
    headers: HeaderMap,
    Form(input): Form<SignUp>,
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
    app_core::password::validate("password", &input.password, &email)?;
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
    let session = create_session(&mut db, user_id, None, false, &headers).await?;
    db.commit().await?;
    let session = session.ok_or(ApiError::NotAuthenticated)?;
    if accounts.mailer.is_some() {
        let accounts = accounts.clone();
        tokio::spawn(async move {
            if let Err(error) = accounts.mail_confirmation(user_id, email).await {
                tracing::error!(%error, "a link to confirm an address was not sent");
            }
        });
    }
    let body = (StatusCode::CREATED, SUCCESS);
    accounts
        .signed_in_response(&headers, &session.token, (address, "signup"), body)
        .await
}

fn optional_name(name: &str) -> Result<String, ApiError> {
    if name.trim().is_empty() {
        return Ok(String::new());
    }
    clean_name("name", name)
}

#[derive(sqlx::FromRow)]
struct InviteRow {
    id: Uuid,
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
        "SELECT i.id, i.organization_id, o.name AS organization_name, i.email, i.level,
             EXISTS (SELECT 1 FROM users u WHERE lower(u.email) = lower(i.email)) AS has_account
         FROM organization_invites i JOIN organizations o ON o.id = i.organization_id
         WHERE i.token_hash = $1 AND i.expires_at > now()
             AND o.deletion_requested_at IS NULL",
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
    Form(input): Form<AcceptInvite>,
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
            app_core::password::validate("password", &password, &invite.email)?;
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
    lock_organization(&mut db, invite.organization_id, Hold::Changed).await?;
    let signed_in = caller.as_ref().map(|caller| caller.user_id);
    if let Some(mut caller) = caller {
        // Whoever lost the account in the meantime must not join with it.
        hold_caller(&mut db, &mut caller, true).await?;
        accounts
            .may_join(&mut db, caller.user_id, &invite.email)
            .await?;
    }
    // The domains can have changed since the invite was sent.
    let fits = "SELECT address_allowed($2, allowed_domains) FROM organizations WHERE id = $1";
    let fits = sqlx::query_scalar(fits)
        .bind(invite.organization_id)
        .bind(&invite.email);
    let fits: bool = fits.fetch_one(&mut *db).await?;
    if !fits {
        return Err(ApiError::Refused(
            "This organization only lets in people with an address of its own domains.",
        ));
    }
    let projects = projects_of_invite(&mut db, invite.id).await?;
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
        session = create_session(&mut db, user_id, None, false, &headers).await?;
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
    join_projects(&mut db, invite.organization_id, user_id, projects).await?;
    sqlx::query("UPDATE users SET last_organization_id = $1, last_team_id = NULL WHERE id = $2")
        .bind(invite.organization_id)
        .bind(user_id)
        .execute(&mut *db)
        .await?;
    let (id, kind) = (invite.organization_id, "OrganizationMembership");
    let detail = json!({
        "name": person_name(&mut db, user_id).await?,
        "level": invite.level,
    });
    record_in_organization(&mut db, id, user_id, kind, user_id, "joined", detail).await?;
    db.commit().await?;
    accounts.tell_of_new_member(id, user_id);
    let body = (StatusCode::CREATED, SUCCESS);
    match session {
        Some(new) => {
            accounts
                .signed_in_response(&headers, &new.token, (address, "invite"), body)
                .await
        }
        None => Ok(body.into_response()),
    }
}

/// Members of a larger organisation do not all want to know, and it would hold up other mails.
const MAX_TOLD: i64 = 100;

/// The projects that come with an invite, before it is deleted, and whether as an admin. Only
/// those whose members the person who sent it may still change.
pub async fn projects_of_invite(
    db: &mut PgConnection,
    invite: Uuid,
) -> Result<Vec<(i64, bool)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT ip.project_id, ip.is_admin
         FROM organization_invites i
         JOIN organization_invite_projects ip ON ip.invite_id = i.id
         JOIN projects p ON p.id = ip.project_id AND p.organization_id = i.organization_id
         JOIN organization_members m
             ON m.organization_id = i.organization_id AND m.user_id = i.created_by
         LEFT JOIN project_members own ON own.project_id = p.id AND own.user_id = m.user_id
         WHERE i.id = $1 AND p.deletion_requested_at IS NULL AND (m.level >= 8 OR own.is_admin)
         ORDER BY ip.project_id",
    )
    .bind(invite)
    .fetch_all(db)
    .await
}

/// After the person has become a member of the organisation.
pub async fn join_projects(
    db: &mut PgConnection,
    organization: Uuid,
    user: i64,
    projects: Vec<(i64, bool)>,
) -> Result<(), sqlx::Error> {
    let (projects, admins): (Vec<i64>, Vec<bool>) = projects.into_iter().unzip();
    sqlx::query(
        "INSERT INTO project_members (project_id, organization_id, user_id, is_admin)
         SELECT t.project, $1, $2, t.is_admin
         FROM unnest($3::bigint[], $4::boolean[]) AS t (project, is_admin)
         ON CONFLICT DO NOTHING",
    )
    .bind(organization)
    .bind(user)
    .bind(projects)
    .bind(admins)
    .execute(db)
    .await?;
    Ok(())
}

impl Accounts {
    /// Tells the others who can see the new member and have switched these mails on for this
    /// organization. In the background.
    pub fn tell_of_new_member(self: &Arc<Self>, organization: Uuid, user: i64) {
        if self.mailer.is_none() {
            return;
        }
        let accounts = self.clone();
        tokio::spawn(async move {
            if let Err(error) = accounts.mail_new_member(organization, user).await {
                tracing::error!(%error, "a mail about a new member was not sent");
            }
        });
    }

    async fn mail_new_member(&self, organization: Uuid, user: i64) -> Result<(), ApiError> {
        let new: Option<(String, String, String)> = sqlx::query_as(
            "SELECT o.name, u.name, u.email
             FROM organization_members m
             JOIN organizations o ON o.id = m.organization_id
             JOIN users u ON u.id = m.user_id
             WHERE m.organization_id = $1 AND m.user_id = $2",
        )
        .bind(organization)
        .bind(user)
        .fetch_optional(&self.pool)
        .await?;
        let Some((organization_name, name, email)) = new else {
            return Ok(());
        };
        let to: Vec<String> = sqlx::query_scalar(
            "SELECT u.email FROM organization_members m
             JOIN organizations o ON o.id = m.organization_id
             JOIN users u ON u.id = m.user_id
             WHERE m.organization_id = $1 AND u.id <> $2 AND u.is_active
                 AND (m.level >= 8 OR o.members_can_see_org_members)
                 AND address_allowed(u.email, o.allowed_domains)
                 AND u.email_verified_at IS NOT NULL
                 AND u.settings #> '{notifications,member_joined}' @> to_jsonb($1::text)
             ORDER BY m.level DESC, m.joined_at LIMIT $3",
        )
        .bind(organization)
        .bind(user)
        .bind(MAX_TOLD)
        .fetch_all(&self.pool)
        .await?;
        let who = match name.as_str() {
            "" => email,
            name => format!("{name} ({email})"),
        };
        let site = &self.site;
        let subject = format!("{who} joined {organization_name}");
        let text = format!(
            "{who} accepted an invite and is a member of {organization_name} now.\n\n\
             See all members, and remove who does not belong there:\n\
             {site}/settings/organization-members\n\n\
             You can turn these mails off in the settings of your account.\n"
        );
        for to in to {
            // One address that does not work must not keep it from the others.
            if let Err(error) = self.mail(to, &subject, text.clone()).await {
                tracing::warn!(%error, "could not tell a member about a new one");
            }
        }
        Ok(())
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
    Form(input): Form<Login>,
) -> Result<Response, ApiError> {
    let start = accounts.clock.now();
    accounts.check_foreign_origin(&headers)?;
    accounts.limits.login_address.check(address)?;
    let account = accounts.account_of(input.email.trim()).await?;
    let _turn = accounts.logins.start(place(&account, address))?;
    let shared = accounts.limits.login_account.check(&account, address)?;
    if shared == Shared::Busy && !accounts.is_known(&account, address) {
        // Slower for whoever comes from a new address, but never closed.
        accounts.clock.sleep(SLOWED_DOWN).await;
    }
    let user = accounts.check_login(&account, input.password).await?;
    let Some((user, seen)) = user else {
        return Err(login_failed(&accounts, start).await);
    };
    accounts.limits.login_account.refund(&account, address);
    accounts.limits.login_address.refund(address);
    let mut db = accounts.pool.begin().await?;
    let session = create_session(&mut db, user.id, Some(&seen), false, &headers).await?;
    db.commit().await?;
    let Some(NewSession { token, verified }) = session else {
        return Err(login_failed(&accounts, start).await);
    };
    if !verified {
        let detail = "2FA is required.";
        let body = http::error(StatusCode::UNAUTHORIZED, "2fa_required", detail);
        let how = (address, "password");
        return accounts
            .signed_in_response(&headers, &token, how, body)
            .await;
    }
    accounts.known.insert(place(&account, address), ()).await;
    let how = (address, "password");
    accounts
        .signed_in_response(&headers, &token, how, SUCCESS)
        .await
}

/// Waits first, so that all failed logins take the same time.
async fn login_failed(accounts: &Accounts, start: Duration) -> ApiError {
    let now = accounts.clock.now();
    let mut end = start + FAILED_LOGIN;
    // A login that took longer waits for the next step, not for its own time.
    while end < now {
        end += FAILED_LOGIN;
    }
    accounts.clock.sleep(end - now).await;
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
    Client(address): Client,
    headers: HeaderMap,
    Form(input): Form<SecondFactor>,
) -> Result<Response, ApiError> {
    accounts.check_origin(&headers)?;
    let pending = accounts.session_token(&headers);
    let pending = sha256(pending.ok_or(ApiError::NotAuthenticated)?);
    let user: Option<(i64, String)> = sqlx::query_as(
        "SELECT u.id, lower(u.email) FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = $1 AND s.verified_at IS NULL AND s.expires_at > now()",
    )
    .bind(&pending)
    .fetch_optional(&accounts.pool)
    .await?;
    let (user_id, account) = user.ok_or(ApiError::NotAuthenticated)?;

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
    let is_right = accounts.check_code(&mut db, user_id, &account, address, &input.token);
    if !is_right.await? {
        return Err(wrong_code("token"));
    }
    let session = create_session(&mut db, user_id, None, true, &headers).await?;
    db.commit().await?;
    let session = session.ok_or(ApiError::NotAuthenticated)?;
    accounts.known.insert(place(&account, address), ()).await;
    accounts
        .signed_in_response(&headers, &session.token, (address, "two_factor"), SUCCESS)
        .await
}

pub fn wrong_code(attr: &str) -> ApiError {
    ApiError::Invalid {
        code: "2fa_invalid",
        detail: "This code is not valid, or was used already.".into(),
        attr: Some(attr.into()),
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
    Form(input): Form<RequestReset>,
) -> Result<Json<Success>, ApiError> {
    accounts.check_foreign_origin(&headers)?;
    let email = clean_email("email", &input.email)?;
    accounts.limits.reset_address.check(address)?;
    let account = accounts.account_of(&email).await?;
    let shared = accounts.limits.reset_account.check(&account, address)?;
    // Each one is a mail, so here others have to wait.
    if shared == Shared::Busy && !accounts.is_known(&account, address) {
        return Err(ApiError::TooManyRequests);
    }
    let user: Option<(i64, String)> =
        sqlx::query_as("SELECT id, email FROM users WHERE lower(email) = $1 AND is_active")
            .bind(account)
            .fetch_optional(&accounts.pool)
            .await?;
    if let Some((user_id, email)) = user.filter(|_| accounts.mailer.is_some()) {
        // In the background, since sending takes time that the answer would show.
        tokio::spawn(async move {
            let link = LinkData {
                mailed: true,
                ..LinkData::default()
            };
            let sent = async {
                let token = create_link(&accounts.pool, user_id, PASSWORD_RESET, &link).await?;
                accounts.mail_reset(email, &token).await
            };
            if let Err(error) = sent.await {
                tracing::error!(%error, "a password reset was not sent");
            }
        });
    }
    Ok(SUCCESS)
}

/// What belongs to a link for a new password.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkData {
    /// It was sent to the user, which proves that the address is theirs.
    pub mailed: bool,
    /// Made on the server itself, by someone who controls everything.
    pub by_operator: bool,
    /// The admin who asked for it, and where. It works as long as they may do this.
    pub by: Option<i64>,
    pub organization: Option<Uuid>,
    pub remove_second_factor: bool,
    pub remove_api_keys: bool,
}

/// A link for a new password, for whoever runs the server. The second factor and the API
/// keys stay.
pub async fn reset_link(
    pool: &sqlx::PgPool,
    public_url: &str,
    email: &str,
) -> Result<String, ApiError> {
    let site = super::origin(public_url);
    let site = site.ok_or_else(|| ApiError::invalid("public_url", "PUBLIC_URL is not valid."))?;
    let user = "SELECT id FROM users WHERE lower(email) = lower($1) AND is_active";
    let user: Option<i64> = sqlx::query_scalar(user)
        .bind(email.trim())
        .fetch_optional(pool)
        .await?;
    let link = LinkData {
        by_operator: true,
        ..LinkData::default()
    };
    let user = user.ok_or(ApiError::NotFound)?;
    let token = create_link(pool, user, PASSWORD_RESET, &link).await?;
    Ok(format!("{site}/reset/{token}"))
}

/// Lets a user manage the instance, for whoever runs the server.
pub async fn make_instance_admin(pool: &sqlx::PgPool, email: &str) -> Result<(), ApiError> {
    let made = sqlx::query(
        "UPDATE users SET is_instance_admin = true WHERE lower(email) = lower($1) AND is_active",
    );
    match made.bind(email.trim()).execute(pool).await?.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(()),
    }
}

#[derive(sqlx::FromRow)]
struct LinkRow {
    user_id: i64,
    email: String,
    account: String,
    is_confirmed: bool,
    has_2fa: bool,
    #[sqlx(json)]
    data: LinkData,
}

impl LinkRow {
    /// Someone else may have made this account, so the code has to show that it is the
    /// same person. An admin can decide that it is.
    fn needs_code(&self) -> bool {
        self.data.mailed && !self.is_confirmed && self.has_2fa && !self.data.remove_second_factor
    }
}

async fn find_link(db: impl sqlx::PgExecutor<'_>, token: &str) -> Result<LinkRow, ApiError> {
    let link: Option<LinkRow> = sqlx::query_as(
        "SELECT u.id AS user_id, u.email, lower(u.email) AS account,
             u.email_verified_at IS NOT NULL AS is_confirmed,
             EXISTS (SELECT 1 FROM totp_devices d
                 WHERE d.user_id = u.id AND d.confirmed_at IS NOT NULL) AS has_2fa,
             t.data
         FROM one_time_tokens t JOIN users u ON u.id = t.user_id
         WHERE t.token_hash = $1 AND t.purpose = $2 AND t.expires_at > now() AND u.is_active",
    )
    .bind(sha256(token))
    .bind(PASSWORD_RESET.name)
    .fetch_optional(db)
    .await?;
    link.ok_or_else(invalid_link)
}

#[derive(Deserialize, ToSchema)]
pub struct CheckReset {
    /// From the link.
    token: String,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct ResetKey {
    label: String,
    mask_value: String,
    created_at: DateTime<Utc>,
    /// Correct to the hour.
    last_used_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct ResetOrganization {
    id: Uuid,
    name: String,
    joined_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct ResetInfo {
    email: String,
    /// `code` is needed: a code of the second factor, or a backup code.
    needs_code: bool,
    /// False: nobody has shown yet that the address is theirs, so someone else may have
    /// prepared the account. Then `remove_api_keys` is needed if there are any keys.
    is_email_verified: bool,
    api_keys: Vec<ResetKey>,
    /// For `leave_organizations`. Empty if the address is confirmed.
    organizations: Vec<ResetOrganization>,
    /// An admin has chosen to remove these with this link.
    removes_second_factor: bool,
    removes_api_keys: bool,
}

/// What a link for a new password will do. Does not use it up.
#[utoipa::path(post, path = "/api/reset/check/", operation_id = "checkPasswordReset",
    tag = "login", request_body = CheckReset,
    responses((status = 200, body = ResetInfo), (status = "4XX", body = ErrorBody)))]
pub async fn check_reset(
    Service(accounts): Service,
    Client(address): Client,
    headers: HeaderMap,
    Form(input): Form<CheckReset>,
) -> Result<Json<ResetInfo>, ApiError> {
    accounts.check_foreign_origin(&headers)?;
    accounts.limits.reset_address.check(address)?;
    let link = find_link(&accounts.pool, &input.token).await?;
    let api_keys = sqlx::query_as(
        "SELECT label, mask_value, created_at, last_used_at FROM personal_api_keys
         WHERE user_id = $1 ORDER BY created_at DESC, id",
    );
    let api_keys = api_keys.bind(link.user_id);
    let organizations = sqlx::query_as(
        "SELECT o.id, o.name, m.joined_at
         FROM organization_members m JOIN organizations o ON o.id = m.organization_id
         WHERE m.user_id = $1 AND NOT $2 AND o.deletion_requested_at IS NULL
         ORDER BY o.name, o.id",
    );
    let organizations = organizations.bind(link.user_id).bind(link.is_confirmed);
    Ok(Json(ResetInfo {
        needs_code: link.needs_code(),
        is_email_verified: link.is_confirmed,
        api_keys: api_keys.fetch_all(&accounts.pool).await?,
        organizations: organizations.fetch_all(&accounts.pool).await?,
        removes_second_factor: link.data.remove_second_factor,
        removes_api_keys: link.data.remove_api_keys,
        email: link.email,
    }))
}

#[derive(Deserialize, ToSchema)]
pub struct CompleteReset {
    /// From the link.
    token: String,
    password: String,
    /// Of the second factor, or a backup code. See `needs_code` of the check.
    code: Option<String>,
    /// Removes the user's API keys. Has to be sent if the address was never confirmed
    /// and there are keys: only the user knows whether they are their own.
    remove_api_keys: Option<bool>,
    /// Ids of organisations to leave. One without other members and events is deleted.
    /// Fails with 409 if the user is the only owner of any other.
    #[serde(default)]
    leave_organizations: Vec<Uuid>,
}

#[derive(Serialize, ToSchema)]
pub struct ResetDone {
    success: bool,
    removed_api_keys: u64,
    removed_second_factor: bool,
    /// Those that were deleted count as well.
    left_organizations: usize,
    deleted_organizations: usize,
}

/// Sets a new password and ends all sessions of the user, and the invites and links for
/// a new password that they made for others. Connected apps are disconnected. The link works
/// once. API keys
/// and the second factor stay, unless the request or the admin who made the link says
/// otherwise.
#[utoipa::path(post, path = "/api/reset/complete/", operation_id = "completePasswordReset",
    tag = "login", request_body = CompleteReset,
    responses((status = 200, body = ResetDone), (status = "4XX", body = ErrorBody)))]
pub async fn complete_reset(
    Service(accounts): Service,
    Client(address): Client,
    headers: HeaderMap,
    Form(input): Form<CompleteReset>,
) -> Result<Json<ResetDone>, ApiError> {
    accounts.check_foreign_origin(&headers)?;
    accounts.limits.reset_address.check(address)?;
    let link = find_link(&accounts.pool, &input.token).await?;
    app_core::password::validate("password", &input.password, &link.email)?;
    let hash = accounts.hasher.hash(input.password).await?;

    let leaving = &input.leave_organizations;
    let own = accounts.hold_user(link.user_id, leaving, None).await;
    let mut own = own.map_err(|error| match error {
        ApiError::NotAuthenticated => invalid_link(),
        error => error,
    })?;
    let user_id = own.user_id;
    // Again, now that nothing can change. The link may be used up.
    let link = find_link(&mut *own.db, &input.token).await?;
    let still_allowed = match (link.data.by, link.data.organization) {
        (Some(by), Some(organization)) => may_reset(&mut own.db, organization, by, user_id).await?,
        _ => link.data.mailed || link.data.by_operator,
    };
    if !still_allowed {
        return Err(invalid_link());
    }
    if link.needs_code() {
        let code = input.code.ok_or_else(|| ApiError::Invalid {
            code: "2fa_required",
            detail: "Enter a code of your authenticator app or a backup code.".into(),
            attr: Some("code".into()),
        })?;
        let is_right = accounts.check_code(&mut own.db, user_id, &link.account, address, &code);
        if !is_right.await? {
            return Err(wrong_code("code"));
        }
    }
    let remove_keys = link.data.remove_api_keys || input.remove_api_keys == Some(true);
    if !link.is_confirmed && !remove_keys && input.remove_api_keys.is_none() {
        let any = "SELECT EXISTS (SELECT 1 FROM personal_api_keys WHERE user_id = $1)";
        let any: bool = sqlx::query_scalar(any)
            .bind(user_id)
            .fetch_one(&mut *own.db)
            .await?;
        if any {
            return Err(ApiError::Invalid {
                code: "choice_required",
                detail: "This account has API keys. Say whether to remove them.".into(),
                attr: Some("remove_api_keys".into()),
            });
        }
    }
    let mut removed_api_keys = 0;
    if remove_keys {
        let removed = sqlx::query("DELETE FROM personal_api_keys WHERE user_id = $1");
        let removed = removed.bind(user_id).execute(&mut *own.db).await?;
        removed_api_keys = removed.rows_affected();
    }
    let removed_second_factor = link.data.remove_second_factor && link.has_2fa;
    if link.data.remove_second_factor {
        remove_second_factor(&mut own.db, user_id).await?;
    }
    if link.data.mailed {
        sqlx::query(
            "UPDATE users SET email_verified_at = coalesce(email_verified_at, now()) WHERE id = $1",
        )
        .bind(user_id)
        .execute(&mut *own.db)
        .await?;
    }
    let detail = json!({
        "by": link.data.by,
        "removed_api_keys": removed_api_keys,
        "removed_second_factor": removed_second_factor,
    });
    set_password(&mut own, &hash, None, "password_reset", detail).await?;
    // Whoever had the session may have made them, to come back later.
    for query in [
        "DELETE FROM organization_invites WHERE created_by = $1",
        "DELETE FROM one_time_tokens
         WHERE purpose = 'password_reset' AND (data->>'by')::bigint = $1",
    ] {
        sqlx::query(query)
            .bind(user_id)
            .execute(&mut *own.db)
            .await?;
    }
    let (mut left_organizations, mut deleted_organizations) = (0, 0);
    let mut gone = Vec::new();
    for organization in own.organizations.clone() {
        if !leaving.contains(&organization) {
            continue;
        }
        let level = member_level(&mut own.db, organization, user_id).await?;
        if level == Some(Level::Owner) {
            let (is_alone, has_events): (bool, bool) = sqlx::query_as(
                "SELECT NOT EXISTS (SELECT 1 FROM organization_members
                         WHERE organization_id = $1 AND user_id <> $2),
                     EXISTS (SELECT 1 FROM teams t JOIN projects p ON p.id = t.project_id
                         WHERE p.organization_id = $1 AND t.ingested_event)",
            )
            .bind(organization)
            .bind(user_id)
            .fetch_one(&mut *own.db)
            .await?;
            if is_alone && !has_events {
                let teams = accounts.team_tokens(&mut *own.db, None, Some(organization));
                gone.extend(teams.await?);
                let what = app_deletion::What::Organization(organization);
                app_deletion::request(&mut own.db, what, Some(user_id)).await?;
                left_organizations += 1;
                deleted_organizations += 1;
                continue;
            }
            let other = check_other_owner(&mut own.db, organization, user_id).await;
            other.map_err(|error| match error {
                ApiError::Conflict(_) => ApiError::Conflict(
                    "You are the only owner of an organization that has other members or \
                     events, so you cannot leave it here. Set the password without leaving \
                     it. Then delete it or make someone else an owner."
                        .into(),
                ),
                error => error,
            })?;
        }
        end_membership(&mut own.db, organization, user_id).await?;
        let kind = "OrganizationMembership";
        let detail = json!({});
        record_in_organization(
            &mut own.db,
            organization,
            user_id,
            kind,
            user_id,
            "left",
            detail,
        )
        .await?;
        left_organizations += 1;
    }
    own.db.commit().await?;
    accounts.forget_teams(&gone).await;
    accounts.forget_places(user_id).await?;
    Ok(Json(ResetDone {
        success: true,
        removed_api_keys,
        removed_second_factor,
        left_organizations,
        deleted_organizations,
    }))
}

pub async fn remove_second_factor(db: &mut PgConnection, user_id: i64) -> Result<(), sqlx::Error> {
    for query in [
        "DELETE FROM totp_devices WHERE user_id = $1",
        "DELETE FROM backup_codes WHERE user_id = $1",
    ] {
        sqlx::query(query).bind(user_id).execute(&mut *db).await?;
    }
    Ok(())
}

pub fn invalid_link() -> ApiError {
    ApiError::Invalid {
        code: "invalid_token",
        detail: "This link is not valid any more. Ask for a new one.".into(),
        attr: Some("token".into()),
    }
}

/// Ends every session but `keep`, every link for a new password or address, and every connected
/// app: whoever had a session could connect one without the password.
pub async fn set_password(
    own: &mut Own,
    hash: &str,
    keep: Option<&[u8]>,
    action: &str,
    detail: serde_json::Value,
) -> Result<(), sqlx::Error> {
    let user_id = own.user_id;
    sqlx::query("UPDATE users SET password_hash = $1 WHERE id = $2")
        .bind(hash)
        .bind(user_id)
        .execute(&mut *own.db)
        .await?;
    end_sessions(&mut own.db, user_id, keep).await?;
    sqlx::query("DELETE FROM oauth_grants WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *own.db)
        .await?;
    sqlx::query("DELETE FROM one_time_tokens WHERE user_id = $1 AND purpose = ANY($2)")
        .bind(user_id)
        .bind([PASSWORD_RESET.name, CHANGE_EMAIL.name])
        .execute(&mut *own.db)
        .await?;
    own.record("User", user_id, action, detail).await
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
