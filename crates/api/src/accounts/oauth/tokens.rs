//! The endpoints that an app asks itself, without the person: tokens for a code or for an
//! older token, and what a token is.

use app_core::auth::Scope;
use app_core::error::ApiError;
use axum::Json;
use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use sqlx::PgConnection;
use subtle::ConstantTimeEq as _;
use uuid::Uuid;

use super::super::Accounts;
use super::super::crypto::{key_hash, random_token};
use super::super::http::{Client as Address, Service, bearer};
use super::{ACCESS_PREFIX, GRANT, REFRESH_PREFIX, Refused, read};

const ACCESS_SECONDS: i32 = 60 * 60;
const REFRESH_SECONDS: i32 = 30 * 24 * 60 * 60;
/// A client that asks twice at once, or whose answer got lost, is no thief. It gets nothing
/// for the old token, but the app stays connected.
const SAME_MOMENT: i32 = 10;

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct TokenRequest {
    grant_type: String,
    client_id: Option<String>,
    code: Option<String>,
    code_verifier: Option<String>,
    redirect_uri: Option<String>,
    refresh_token: Option<String>,
    scope: Option<String>,
    resource: Option<String>,
}

/// The same for everything that is wrong with a code or a token.
fn invalid_grant() -> Refused {
    let detail = "The code or token is not valid any more. Connect the app again.";
    Refused::new("invalid_grant", detail)
}

fn needed(value: Option<String>, name: &str) -> Result<String, Refused> {
    let value = value.filter(|value| !value.is_empty() && !value.contains('\0'));
    value.ok_or_else(|| Refused::new("invalid_request", format!("{name} is needed.")))
}

/// Whether `verifier` is what `challenge` was made from.
fn is_verified(verifier: &str, challenge: &str) -> bool {
    let is_fine = (43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte));
    let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
    is_fine && bool::from(hash.as_bytes().ct_eq(challenge.as_bytes()))
}

#[derive(sqlx::FromRow)]
struct Grant {
    id: Uuid,
    client_id: String,
    redirect_uri: String,
    scopes: Vec<String>,
}

/// Finds the grant of a code or token and locks it, before anything else of it is read:
/// disconnecting the app locks in the same order.
async fn hold(
    db: &mut PgConnection,
    query: &'static str,
    hash: &str,
    client: &str,
) -> Result<Grant, Refused> {
    let grant: Option<Grant> = sqlx::query_as(query).bind(hash).fetch_optional(db).await?;
    // Another client learns nothing, and ends nothing either.
    let grant = grant.filter(|grant| grant.client_id == client);
    grant.ok_or_else(invalid_grant)
}

/// Somebody else has it too, so nobody may go on with it.
async fn end(db: &mut PgConnection, grant: Uuid) -> Result<(), Refused> {
    let gone = sqlx::query("DELETE FROM oauth_grants WHERE id = $1");
    gone.bind(grant).execute(db).await?;
    tracing::warn!(%grant, "a used code or token of a connected app came again; it is disconnected");
    Ok(())
}

/// A new pair. `narrow`: fewer scopes than the person allowed.
async fn give(
    db: &mut PgConnection,
    grant: &Grant,
    narrow: Option<Vec<String>>,
) -> Result<Json<Value>, Refused> {
    let (access, refresh) = (random_token(ACCESS_PREFIX), random_token(REFRESH_PREFIX));
    for (token, is_refresh, seconds, scopes) in [
        (&access, false, ACCESS_SECONDS, &narrow),
        // The next one may have all scopes again (RFC 6749, section 6).
        (&refresh, true, REFRESH_SECONDS, &None),
    ] {
        sqlx::query(
            "INSERT INTO oauth_tokens (token_hash, grant_id, is_refresh, scopes, expires_at)
             VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5))",
        )
        .bind(key_hash(token))
        .bind(grant.id)
        .bind(is_refresh)
        .bind(scopes)
        .bind(f64::from(seconds))
        .execute(&mut *db)
        .await?;
    }
    let scopes = narrow.as_ref().unwrap_or(&grant.scopes);
    Ok(Json(json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": ACCESS_SECONDS,
        "refresh_token": refresh,
        "scope": scopes.join(" "),
    })))
}

/// Tokens for a code, or for a refresh token.
pub async fn token(
    Service(accounts): Service,
    Address(address): Address,
    request: Request,
) -> Result<Json<Value>, Refused> {
    accounts.limits.tokens.check(address)?;
    let input: TokenRequest = read(request).await?;
    let resource = input.resource.as_deref();
    if resource.is_some_and(|resource| !accounts.is_ours(resource)) {
        let detail = "This server gives no tokens for another one.";
        return Err(Refused::new("invalid_target", detail));
    }
    match input.grant_type.as_str() {
        "authorization_code" => accounts.for_code(input).await,
        "refresh_token" => accounts.for_token(input).await,
        _ => {
            let detail = "grant_type is authorization_code or refresh_token.";
            Err(Refused::new("unsupported_grant_type", detail))
        }
    }
}

impl Accounts {
    async fn for_code(&self, input: TokenRequest) -> Result<Json<Value>, Refused> {
        let client = needed(input.client_id, "client_id")?;
        let verifier = needed(input.code_verifier, "code_verifier")?;
        let hash = key_hash(&needed(input.code, "code")?);
        let mut db = self.pool.begin().await?;
        let query = "SELECT g.id, g.client_id, g.redirect_uri, g.scopes FROM oauth_grants g
             JOIN users u ON u.id = g.user_id AND u.is_active
             WHERE g.id = (SELECT grant_id FROM oauth_codes WHERE code_hash = $1)
             FOR UPDATE OF g";
        let grant = hold(&mut db, query, &hash, &client).await?;
        let code: Option<(String, bool, bool)> = sqlx::query_as(
            "SELECT challenge, expires_at > now(), used_at IS NOT NULL
             FROM oauth_codes WHERE code_hash = $1",
        )
        .bind(&hash)
        .fetch_optional(&mut *db)
        .await?;
        let (challenge, is_fresh, is_used) = code.ok_or_else(invalid_grant)?;
        if is_used {
            end(&mut db, grant.id).await?;
            db.commit().await?;
            return Err(invalid_grant());
        }
        // Also the port, unlike when it was registered.
        let same = |uri: &str| {
            let uri = uri.parse::<reqwest::Url>();
            uri.is_ok_and(|uri| uri.as_str() == grant.redirect_uri)
        };
        let is_same = input.redirect_uri.as_deref().is_none_or(same);
        if !is_fresh || !is_same || !is_verified(&verifier, &challenge) {
            return Err(invalid_grant());
        }
        let used = sqlx::query("UPDATE oauth_codes SET used_at = now() WHERE code_hash = $1");
        used.bind(&hash).execute(&mut *db).await?;
        let tokens = give(&mut db, &grant, None).await?;
        db.commit().await?;
        Ok(tokens)
    }

    async fn for_token(&self, input: TokenRequest) -> Result<Json<Value>, Refused> {
        let client = needed(input.client_id, "client_id")?;
        let hash = key_hash(&needed(input.refresh_token, "refresh_token")?);
        let mut db = self.pool.begin().await?;
        let query = "SELECT g.id, g.client_id, g.redirect_uri, g.scopes FROM oauth_grants g
             JOIN users u ON u.id = g.user_id AND u.is_active
             WHERE g.id = (SELECT grant_id FROM oauth_tokens
                 WHERE token_hash = $1 AND is_refresh)
             FOR UPDATE OF g";
        let grant = hold(&mut db, query, &hash, &client).await?;
        let token: Option<(bool, bool, bool)> = sqlx::query_as(
            "SELECT expires_at > now(), used_at IS NOT NULL,
                 coalesce(used_at > now() - make_interval(secs => $2), false)
             FROM oauth_tokens WHERE token_hash = $1",
        )
        .bind(&hash)
        .bind(f64::from(SAME_MOMENT))
        .fetch_optional(&mut *db)
        .await?;
        let (is_fresh, is_used, is_same_moment) = token.ok_or_else(invalid_grant)?;
        if is_used && !is_same_moment {
            end(&mut db, grant.id).await?;
            db.commit().await?;
            return Err(invalid_grant());
        }
        if is_used || !is_fresh {
            return Err(invalid_grant());
        }
        let narrow = match input.scope.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(scope) => {
                let asked: Vec<String> = scope.split_whitespace().map(str::to_owned).collect();
                let is_allowed = |scope: &String| match scope.split_once(':') {
                    Some((object, action)) => {
                        let all = grant.scopes.iter();
                        let same =
                            |one: &&String| one.split_once(':').map(|one| one.0) == Some(object);
                        let mut same = all.filter(same);
                        same.any(|one| {
                            one == scope || (action == "read" && one.ends_with(":write"))
                        })
                    }
                    None => false,
                };
                if !asked.iter().all(is_allowed) {
                    let detail = "The person did not allow the app one of the scopes.";
                    return Err(Refused::new("invalid_scope", detail));
                }
                Some(asked)
            }
        };
        // After the check for a thief, which must not depend on it. The token stays good.
        self.limits.refreshes.check(grant.id)?;
        let used = sqlx::query("UPDATE oauth_tokens SET used_at = now() WHERE token_hash = $1");
        used.bind(&hash).execute(&mut *db).await?;
        let tokens = give(&mut db, &grant, narrow).await?;
        db.commit().await?;
        Ok(tokens)
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct OneToken {
    token: String,
    client_id: Option<String>,
}

/// Ends a token (RFC 7009). With a refresh token the app is disconnected. The answer is the
/// same if there is no such token.
pub async fn revoke(
    Service(accounts): Service,
    Address(address): Address,
    request: Request,
) -> Result<StatusCode, Refused> {
    accounts.limits.tokens.check(address)?;
    let input: OneToken = read(request).await?;
    let hash = key_hash(&input.token);
    // The database cannot take it, and no app has such an id.
    if input
        .client_id
        .as_deref()
        .is_some_and(|id| id.contains('\0'))
    {
        return Ok(StatusCode::OK);
    }
    for query in [
        "DELETE FROM oauth_grants g USING oauth_tokens t
         WHERE t.token_hash = $1 AND t.is_refresh AND g.id = t.grant_id
             AND ($2::text IS NULL OR g.client_id = $2)",
        "DELETE FROM oauth_tokens t USING oauth_grants g
         WHERE t.token_hash = $1 AND NOT t.is_refresh AND g.id = t.grant_id
             AND ($2::text IS NULL OR g.client_id = $2)",
    ] {
        let done = sqlx::query(query).bind(&hash).bind(&input.client_id);
        done.execute(&accounts.pool).await?;
    }
    Ok(StatusCode::OK)
}

/// What a token is (RFC 7662). Only for the one who has it: it is the key of this request too.
pub async fn introspect(
    Service(accounts): Service,
    Address(address): Address,
    headers: HeaderMap,
    request: Request,
) -> Result<Response, Refused> {
    accounts.limits.tokens.check(address)?;
    let input: OneToken = read(request).await?;
    let own = bearer(&headers).unwrap_or_default();
    if own.is_empty() || !bool::from(own.as_bytes().ct_eq(input.token.as_bytes())) {
        return Err(ApiError::NotAuthenticated.into());
    }
    let grant = match accounts.own_key(&headers).await {
        Ok((_, id)) => id,
        Err(ApiError::NotAuthenticated | ApiError::Forbidden) => String::new(),
        Err(error) => return Err(error.into()),
    };
    // Other keys are no tokens of ours to tell about here.
    let Some(grant) = grant.strip_prefix(GRANT) else {
        return Ok(Json(json!({"active": false})).into_response());
    };
    let found: Option<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object(
             'active', true,
             'scope', array_to_string(coalesce(t.scopes, g.scopes), ' '),
             'client_id', g.client_id,
             'client_name', c.name,
             'token_type', 'Bearer',
             'exp', extract(epoch FROM t.expires_at)::bigint,
             'sub', u.uuid,
             'user_distinct_id', u.uuid,
             'scoped_teams', coalesce(to_jsonb(g.scoped_teams), '[]'),
             'scoped_organizations', coalesce(to_jsonb(g.scoped_organizations), '[]'),
             'current_team_id', coalesce(g.default_team, CASE WHEN g.scoped_teams IS NULL
                 AND g.scoped_organizations IS NULL THEN u.last_team_id END),
             'current_organization_id', CASE WHEN g.scoped_teams IS NULL
                 AND (g.scoped_organizations IS NULL
                     OR u.last_organization_id = ANY(g.scoped_organizations))
                 THEN u.last_organization_id END)
         FROM oauth_tokens t JOIN oauth_grants g ON g.id = t.grant_id
         JOIN oauth_clients c ON c.id = g.client_id JOIN users u ON u.id = g.user_id
         WHERE t.token_hash = $1 AND g.id = $2::text::uuid",
    )
    .bind(key_hash(own))
    .bind(grant)
    .fetch_optional(&accounts.pool)
    .await?;
    let found = found.unwrap_or_else(|| json!({"active": false}));
    Ok(Json(found).into_response())
}

/// Who connected the app.
pub async fn userinfo(
    Service(accounts): Service,
    headers: HeaderMap,
) -> Result<Json<Value>, Refused> {
    let caller = accounts.caller(&headers, Scope::read("user")).await?;
    // Not with the cookie of a browser.
    if caller.key().is_none() {
        return Err(ApiError::NotAuthenticated.into());
    }
    let user: (Uuid, String, String, bool) = sqlx::query_as(
        "SELECT uuid, email, name, email_verified_at IS NOT NULL FROM users WHERE id = $1",
    )
    .bind(caller.user_id)
    .fetch_one(&accounts.pool)
    .await?;
    let (sub, email, name, is_verified) = user;
    Ok(Json(json!({
        "sub": sub, "email": email, "email_verified": is_verified, "name": name,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_the_verifier() {
        // From RFC 7636, appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(is_verified(verifier, challenge));
        assert!(!is_verified(challenge, challenge));
        assert!(!is_verified(verifier, verifier));
        assert!(!is_verified("", ""));
        assert!(!is_verified(&"a".repeat(42), challenge));
    }
}
