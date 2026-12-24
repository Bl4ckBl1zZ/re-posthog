//! The page where a person allows an app something, and the list of those that they allowed.
//! Both need a session: a key or an app cannot connect another app.

use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::super::Accounts;
use super::super::access::{Caller, Which};
use super::super::crypto::{key_hash, random_token};
use super::super::http::{Body, Ids, Params, Service};
use super::super::organizations::OrganizationBasic;
use super::super::projects::Project;
use super::clients::{Client, Target, target};
use super::{BASIC, scopes};

const CODE_SECONDS: i32 = 60;
const MAX_STATE: usize = 4096;
/// Of one user. Those that have ended go within a day.
const MAX_GRANTS: i64 = 200;

/// What the app put into the address, as the browser brought it.
#[derive(Default, Deserialize, Serialize, IntoParams, ToSchema)]
#[into_params(parameter_in = Query)]
#[serde(default)]
pub struct AuthorizeRequest {
    client_id: String,
    redirect_uri: Option<String>,
    response_type: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    scope: Option<String>,
    state: Option<String>,
    resource: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct AskingApp {
    name: String,
    uri: Option<String>,
    /// The site that has the document of the app. Null: it registered itself, and nobody
    /// vouches for its name.
    host: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct Authorization {
    app: AskingApp,
    /// Where the answer goes. That is all that is sure about the app.
    redirect_uri: String,
    /// Its host with the port, or the scheme of an app.
    redirect_host: String,
    redirect_target: Target,
    /// What it may be allowed, such as `insight:read`.
    scopes: Vec<String>,
    /// Those that every app gets.
    basic_scopes: Vec<String>,
    organizations: Vec<OrganizationBasic>,
    projects: Vec<Project>,
    /// The environment that the user opened last.
    current_team: Option<i64>,
    /// Why the app cannot be connected.
    problem: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct Decision {
    request: AuthorizeRequest,
    /// False: the app is told that the person said no.
    allow: bool,
    #[serde(default)]
    scopes: Vec<String>,
    /// Ids of environments. None or empty: no limit.
    #[serde(default)]
    scoped_teams: Option<Vec<i64>>,
    /// None or empty: no limit.
    #[serde(default)]
    scoped_organizations: Option<Vec<Uuid>>,
    /// Where tools look that are not told a project.
    #[serde(default)]
    default_team: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct Decided {
    /// Where the browser goes now, with the answer.
    url: String,
}

/// Why an app gets no code, in the words of OAuth and in ours.
type Problem = (&'static str, &'static str);

/// Only what is there and has the right form. `Err` is told to the app if the person wants.
fn problem_of(accounts: &Accounts, request: &AuthorizeRequest) -> Option<Problem> {
    if request.response_type.as_deref() != Some("code") {
        return Some((
            "unsupported_response_type",
            "The app asks for something else than a code.",
        ));
    }
    let challenge = request.code_challenge.as_deref().unwrap_or_default();
    let is_hash = challenge.len() == 43
        && challenge
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte));
    if request.code_challenge_method.as_deref() != Some("S256") || !is_hash {
        return Some((
            "invalid_request",
            "The app does not protect its code. It needs PKCE with S256.",
        ));
    }
    let resource = request.resource.as_deref();
    if resource.is_some_and(|resource| !accounts.is_ours(resource)) {
        return Some((
            "invalid_target",
            "The app wants a token for another server than this one.",
        ));
    }
    None
}

/// What the app asks for, as far as there is such a thing. Everything if it says nothing: the
/// person chooses.
fn asked_scopes(scope: Option<&str>) -> Vec<String> {
    let all = scopes();
    let asked = scope.unwrap_or_default().split_whitespace();
    let asked: Vec<_> = asked.filter(|scope| all.contains(scope)).collect();
    let chosen = all
        .into_iter()
        .filter(|scope| asked.is_empty() || asked.contains(scope));
    chosen.map(str::to_owned).collect()
}

/// `write` includes `read`.
fn may_give(asked: &[String], scope: &str) -> bool {
    asked.iter().any(|one| one == scope)
        || scope.strip_suffix(":read").is_some_and(|object| {
            let write = format!("{object}:write");
            asked.contains(&write)
        })
}

/// The address with the answer in it. `iss` says who answers, so that the app does not send
/// the code to another server (RFC 9207).
fn answer(accounts: &Accounts, mut to: Url, state: Option<&str>, pairs: &[(&str, &str)]) -> String {
    {
        let mut query = to.query_pairs_mut();
        query.extend_pairs(pairs);
        if let Some(state) = state {
            query.append_pair("state", state);
        }
        query.append_pair("iss", &accounts.site);
    }
    to.into()
}

impl Accounts {
    /// Errors here are about the app or its address. Then nothing may be sent there.
    async fn asking(
        &self,
        caller: &Caller,
        request: &AuthorizeRequest,
    ) -> Result<(Client, Url), ApiError> {
        let state = request.state.as_deref().unwrap_or_default();
        if state.len() > MAX_STATE {
            return Err(ApiError::invalid("state", "The app sent too much."));
        }
        let client = self.oauth_client(caller.user_id, &request.client_id);
        let client = client.await?;
        let url = client.redirect(request.redirect_uri.as_deref());
        let url = url.ok_or_else(|| {
            let detail = "The app wants the answer at an address that it has not registered.";
            ApiError::invalid("redirect_uri", detail)
        })?;
        Ok((client, url))
    }
}

/// What the page shows before a person connects an app. Needs a session.
#[utoipa::path(get, path = "/api/oauth/authorize/", operation_id = "getAuthorization",
    tag = "connected apps", params(AuthorizeRequest),
    responses((status = 200, body = Authorization), (status = "4XX", body = ErrorBody)))]
pub async fn show(
    Service(accounts): Service,
    headers: HeaderMap,
    Params(request): Params<AuthorizeRequest>,
) -> Result<Json<Authorization>, ApiError> {
    let caller = accounts.signed_in(&headers, false).await?;
    let (client, url) = accounts.asking(&caller, &request).await?;
    let redirect_target = target(&url);
    let host = url.host_str().unwrap_or_default();
    let redirect_host = match (redirect_target, url.port()) {
        (Target::App, _) => url.scheme().to_owned(),
        (_, Some(port)) => format!("{host}:{port}"),
        _ => host.to_owned(),
    };
    let projects = accounts.visible_projects(&caller, Which::default()).await?;
    Ok(Json(Authorization {
        app: AskingApp {
            host: client.host(),
            name: client.name,
            uri: client.uri,
        },
        redirect_uri: url.into(),
        redirect_host,
        redirect_target,
        scopes: asked_scopes(request.scope.as_deref()),
        basic_scopes: BASIC.map(str::to_owned).to_vec(),
        organizations: accounts.organizations_of(&caller).await?,
        projects,
        current_team: caller.last_team,
        problem: problem_of(&accounts, &request).map(|(_, detail)| detail.to_owned()),
    }))
}

/// Connects an app, or tells it no. The answer has the address to go to. Needs a session.
#[utoipa::path(post, path = "/api/oauth/authorize/", operation_id = "decideAuthorization",
    tag = "connected apps", request_body = Decision,
    responses((status = 200, body = Decided), (status = "4XX", body = ErrorBody)))]
pub async fn decide(
    Service(accounts): Service,
    headers: HeaderMap,
    Body(input): Body<Decision>,
) -> Result<Json<Decided>, ApiError> {
    let mut caller = accounts.signed_in(&headers, true).await?;
    accounts.limits.consents.check(caller.user_id)?;
    // Their session gets in nowhere, and the token of an app would: see `Rules::check`.
    if input.allow && caller.second_factor_due && !caller.has_2fa {
        return Err(ApiError::Refused(
            "Set up a second factor first. Then connect the app.",
        ));
    }
    let request = &input.request;
    let (client, to) = accounts.asking(&caller, request).await?;
    let state = request.state.as_deref();
    let refused = |error: &str| Decided {
        url: answer(&accounts, to.clone(), state, &[("error", error)]),
    };
    if let Some((error, _)) = problem_of(&accounts, request) {
        return Ok(Json(refused(error)));
    }
    if !input.allow {
        return Ok(Json(refused("access_denied")));
    }

    let asked = asked_scopes(request.scope.as_deref());
    let mut scopes = input.scopes;
    if !scopes.iter().all(|scope| may_give(&asked, scope)) {
        let detail = "The app did not ask for one of the scopes.";
        return Err(ApiError::invalid("scopes", detail));
    }
    scopes.extend(BASIC.map(str::to_owned));
    scopes.sort();
    scopes.dedup();
    let limits = accounts.check_limits(&caller, input.scoped_teams, input.scoped_organizations);
    let (teams, organizations) = limits.await?;
    if let Some(team) = input.default_team {
        let projects = accounts.visible_projects(&caller, Which::default()).await?;
        let mut all = projects.iter().flat_map(|project| &project.environments);
        let is_there = all.any(|one| {
            let in_teams = teams.as_ref().is_none_or(|teams| teams.contains(&team));
            let in_organizations = organizations.as_ref();
            let in_organizations =
                in_organizations.is_none_or(|all| all.contains(&one.organization));
            one.id == team && in_teams && in_organizations
        });
        if !is_there {
            let detail = "The app cannot see the project that it should use.";
            return Err(ApiError::invalid("default_team", detail));
        }
    }

    let code = random_token("");
    let mut own = accounts.change_own(&mut caller, None).await?;
    let count = sqlx::query_scalar("SELECT count(*) FROM oauth_grants WHERE user_id = $1");
    let count: i64 = count.bind(caller.user_id).fetch_one(&mut *own.db).await?;
    if count >= MAX_GRANTS {
        let detail = "You have too many connected apps. Disconnect one first.";
        return Err(ApiError::Conflict(detail.into()));
    }
    let used = sqlx::query("UPDATE oauth_clients SET used_at = now() WHERE id = $1");
    used.bind(&client.id).execute(&mut *own.db).await?;
    let grant: Uuid = sqlx::query_scalar(
        "INSERT INTO oauth_grants (user_id, client_id, redirect_uri, scopes, scoped_teams,
             scoped_organizations, default_team)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(caller.user_id)
    .bind(&client.id)
    .bind(to.as_str())
    .bind(&scopes)
    .bind(teams)
    .bind(&organizations)
    .bind(input.default_team)
    .fetch_one(&mut *own.db)
    .await?;
    sqlx::query(
        "INSERT INTO oauth_codes (code_hash, grant_id, challenge, expires_at)
         VALUES ($1, $2, $3, now() + make_interval(secs => $4))",
    )
    .bind(key_hash(&code))
    .bind(grant)
    .bind(request.code_challenge.as_deref().unwrap_or_default())
    .bind(f64::from(CODE_SECONDS))
    .execute(&mut *own.db)
    .await?;
    own.only(organizations.as_deref());
    let detail = json!({"name": client.name, "redirect_uri": to.as_str(), "scopes": scopes});
    own.record("ConnectedApp", grant, "created", detail).await?;
    own.db.commit().await?;
    let url = answer(&accounts, to, state, &[("code", &code)]);
    Ok(Json(Decided { url }))
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct ConnectedApp {
    id: Uuid,
    name: String,
    /// Address of its document, or an id that it got here.
    client_id: String,
    uri: Option<String>,
    /// Where the answer went when it was connected.
    redirect_uri: String,
    scopes: Vec<String>,
    /// Null: every environment of the user.
    scoped_teams: Option<Vec<i64>>,
    /// Null: every organisation of the user.
    scoped_organizations: Option<Vec<Uuid>>,
    default_team: Option<i64>,
    created_at: DateTime<Utc>,
    /// Correct to the hour.
    last_used_at: Option<DateTime<Utc>>,
}

/// Apps that the caller has connected and that can still get in. Needs a session.
#[utoipa::path(get, path = "/api/oauth/apps/", operation_id = "listConnectedApps",
    tag = "connected apps",
    responses((status = 200, body = Vec<ConnectedApp>), (status = "4XX", body = ErrorBody)))]
pub async fn list(
    Service(accounts): Service,
    headers: HeaderMap,
) -> Result<Json<Vec<ConnectedApp>>, ApiError> {
    let caller = accounts.signed_in(&headers, false).await?;
    let apps = sqlx::query_as(
        "SELECT g.id, c.name, g.client_id, c.uri, g.redirect_uri, g.scopes, g.scoped_teams,
             g.scoped_organizations, g.default_team, g.created_at, g.last_used_at
         FROM oauth_grants g JOIN oauth_clients c ON c.id = g.client_id
         WHERE g.user_id = $1 AND EXISTS (SELECT 1 FROM oauth_tokens t
             WHERE t.grant_id = g.id AND t.expires_at > now() AND t.used_at IS NULL)
         ORDER BY coalesce(g.last_used_at, g.created_at) DESC, g.id",
    );
    let apps = apps.bind(caller.user_id).fetch_all(&accounts.pool).await?;
    Ok(Json(apps))
}

/// Disconnects an app. Its tokens stop working at once. Needs a session.
#[utoipa::path(delete, path = "/api/oauth/apps/{id}/", operation_id = "disconnectApp",
    tag = "connected apps", params(("id" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn disconnect(
    Service(accounts): Service,
    Ids(id): Ids<Uuid>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let mut caller = accounts.signed_in(&headers, true).await?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    let gone: Option<(String, Option<Vec<Uuid>>)> = sqlx::query_as(
        "DELETE FROM oauth_grants g USING oauth_clients c
         WHERE g.id = $1 AND g.user_id = $2 AND c.id = g.client_id
         RETURNING c.name, g.scoped_organizations",
    )
    .bind(id)
    .bind(caller.user_id)
    .fetch_optional(&mut *own.db)
    .await?;
    let (name, organizations) = gone.ok_or(ApiError::NotFound)?;
    own.only(organizations.as_deref());
    let detail = json!({ "name": name });
    own.record("ConnectedApp", id, "deleted", detail).await?;
    own.db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_for_no_more_than_there_is() {
        let asked = asked_scopes(Some("insight:read * offline_access openid nothing:read"));
        assert_eq!(asked, ["insight:read"]);
        let all = asked_scopes(None);
        assert_eq!(all.len(), scopes().len());
        assert!(!all.contains(&"*".to_owned()));
        let asked = ["insight:write".to_owned()];
        assert!(may_give(&asked, "insight:read") && may_give(&asked, "insight:write"));
        assert!(!may_give(&asked, "dashboard:read") && !may_give(&asked, "*"));
        assert!(!may_give(&["insight:read".to_owned()], "insight:write"));
    }
}
