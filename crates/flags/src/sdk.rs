//! The endpoints that SDKs call.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

use app_core::auth::{Scope, TeamAccess};
use app_core::client::behind_tunnel;
use app_core::config::Config;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use app_core::teams::Team;
use axum::Json;
use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, OriginalUri, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, any};
use axum::{Extension, Router};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};
use sqlx::types::Json as Stored;
use sqlx::{PgPool, Row as _};
use std::sync::Arc;
use uuid::Uuid;

use crate::errors::SdkError;
use crate::evaluate::{self, Evaluation};
use crate::matching::Settings;
use crate::model::Definitions;
use crate::request::{self, FlagsRequest};
use crate::response::{FlagsResponse, Shape};
use crate::store::{self, Deadline, store, weak_etag};
use crate::{PAYLOAD_PURPOSE, config, suppression, surveys};

type Parameters = Query<HashMap<String, String>>;

const JSON: (HeaderName, &str) = (header::CONTENT_TYPE, "application/json");
/// What a secret key sees instead of an encrypted payload.
pub const REDACTED: &str = "\"********* (encrypted)\"";
const MAX_TOKEN: usize = 200;

pub fn routes() -> Router<Context> {
    let both = |router: Router<Context>, path: &str, method: MethodRouter<Context>| {
        router
            .route(path, method.clone())
            .route(&format!("{path}/"), method)
    };
    let mut flags = Router::new();
    for path in ["/flags", "/decide"] {
        flags = both(flags, path, any(evaluate_flags));
    }
    let flags = flags.layer(DefaultBodyLimit::max(request::MAX_BODY));
    let mut server = Router::new();
    for path in ["/flags/definitions", "/api/feature_flag/local_evaluation"] {
        server = both(server, path, any(definitions));
    }
    let payload = "/api/projects/{team_id}/feature_flags/{id}/remote_config";
    let server = both(server, payload, any(remote_config));
    let flags = flags.merge(server).layer(middleware::from_fn(flags_cors));

    let mut start = Router::new()
        .route("/array/{token}/config", any(array_config))
        .route("/array/{token}/config.js", any(array_config));
    for path in ["/surveys", "/api/surveys"] {
        start = both(start, path, any(surveys));
    }
    start = both(start, "/api/early_access_features", any(sdk_list));
    start = both(start, "/api/web_experiments", any(sdk_list));
    flags.merge(start.layer(middleware::from_fn(plain_cors)))
}

/// PostHog's flags server answers every OPTIONS request itself.
async fn flags_cors(request: Request, next: Next) -> Response {
    cors(request, next, StatusCode::OK, true).await
}

async fn plain_cors(request: Request, next: Next) -> Response {
    cors(request, next, StatusCode::NO_CONTENT, false).await
}

async fn cors(request: Request, next: Next, preflight: StatusCode, flags: bool) -> Response {
    let origin = request.headers().get(header::ORIGIN).cloned();
    let wanted = request
        .headers()
        .get(header::ACCESS_CONTROL_REQUEST_HEADERS)
        .cloned();
    let is_preflight = request.method() == Method::OPTIONS;
    let mut response = match is_preflight {
        true => preflight.into_response(),
        false => next.run(request).await,
    };
    let headers = response.headers_mut();
    let vary = "origin, access-control-request-method, access-control-request-headers";
    headers.append(header::VARY, HeaderValue::from_static(vary));
    let allowed = HeaderValue::from_static("true");
    headers.insert(header::ACCESS_CONTROL_ALLOW_CREDENTIALS, allowed);
    if let Some(origin) = origin {
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    }
    if is_preflight {
        let methods = HeaderValue::from_static("GET,POST,OPTIONS,HEAD");
        headers.insert(header::ACCESS_CONTROL_ALLOW_METHODS, methods);
        if let Some(wanted) = wanted {
            headers.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, wanted);
        }
    } else if flags {
        let exposed = HeaderValue::from_static("x-posthog-rate-limit-warning");
        headers.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, exposed);
    }
    response
}

fn not_allowed(allow: &'static str) -> Response {
    (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, allow)]).into_response()
}

fn empty_json() -> Response {
    ([JSON], Body::empty()).into_response()
}

/// The team of a public token. The database being down is not a wrong token.
async fn team_of(
    context: &Context,
    token: &str,
    deadline: Deadline,
) -> Result<Arc<Team>, SdkError> {
    let team = deadline.wait(context.teams.by_token(token)).await;
    team.map_err(SdkError::unavailable)?
        .ok_or(SdkError::UnknownToken)
}

/// Where a request comes from.
#[derive(Clone)]
struct Client(Option<IpAddr>);

impl Client {
    fn find(headers: &HeaderMap, peer: Option<SocketAddr>, config: &Config) -> Self {
        let sender = Self::sender(headers, peer, config.trusted_proxies);
        // Without trusted proxies, the sender is the connection, which says nothing about the header.
        let header = config.client_ip_header.as_ref();
        let header = header.filter(|_| config.trusted_proxies > 0);
        Self(sender.map(|sender| behind_tunnel(header, headers, sender)))
    }

    fn sender(
        headers: &HeaderMap,
        peer: Option<SocketAddr>,
        trusted_proxies: usize,
    ) -> Option<IpAddr> {
        if trusted_proxies == 0 {
            return peer.map(|peer| peer.ip());
        }
        let forwarded = headers.get_all("x-forwarded-for").iter();
        let forwarded = forwarded.filter_map(|value| value.to_str().ok());
        let hops: Vec<&str> = forwarded.flat_map(|value| value.split(',')).collect();
        let client = hops
            .len()
            .checked_sub(trusted_proxies)
            .map(|index| hops[index].trim());
        client.and_then(|client| {
            let with_port = client.parse::<SocketAddr>().map(|address| address.ip());
            client.parse().or(with_port).ok()
        })
    }
}

async fn evaluate_flags(
    State(context): State<Context>,
    OriginalUri(uri): OriginalUri,
    Query(query): Parameters,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, SdkError> {
    let deadline = Deadline::default();
    let parameter = |name: &str| query.get(name).map(String::as_str);
    let decide = uri.path().starts_with("/decide");
    let (shape, with_config) = Shape::choose(decide, parameter("v"), parameter("config"));
    let request_id = headers
        .get("x-request-id")
        .and_then(|id| id.to_str().ok()?.parse().ok());
    let request_id = request_id.unwrap_or_else(Uuid::now_v7);
    let answer = |config: Option<&Map<String, Value>>, found: Option<(&_, &_)>| {
        let (definitions, evaluation) = (Definitions::default(), Evaluation::default());
        let (definitions, evaluation) = found.unwrap_or((&definitions, &evaluation));
        Json(FlagsResponse {
            shape,
            request_id,
            evaluated_at: Utc::now().timestamp_millis(),
            config,
            definitions,
            evaluation,
        })
        .into_response()
    };
    match method {
        Method::POST => {}
        Method::HEAD => return Ok(empty_json()),
        Method::GET => {
            let minimal = json!({
                "supportedCompression": ["gzip", "gzip-js"],
                "config": {"enable_collect_everything": true},
                "toolbarParams": {},
                "isAuthenticated": false,
                "sessionRecording": false,
            });
            return Ok(answer(minimal.as_object(), None));
        }
        _ => return Ok(not_allowed("GET, POST, OPTIONS, HEAD")),
    }

    let request = FlagsRequest::decode(&headers, parameter("compression"), &body)?;
    let _place = request.place()?;
    let team = team_of(&context, request.token()?, deadline).await?;
    let (surveys, suppressed) = match with_config {
        true => tokio::join!(
            surveys::remote_config(&context, &team),
            suppression::rules(&context, &team, deadline),
        ),
        false => Default::default(),
    };
    let config = |has_flags| {
        with_config.then(|| {
            let mut config = config::build(&team, has_flags, &suppressed, &headers);
            config.insert("surveys".into(), surveys.clone());
            config
        })
    };
    if request.flags_disabled() {
        let has_flags = match with_config {
            true => has_flags(&context, &team, deadline).await,
            false => true,
        };
        return Ok(answer(config(has_flags).as_ref(), None));
    }
    let mut subject = request.subject()?;
    if request.wants_geoip() {
        let peer = peer.map(|Extension(ConnectInfo(peer))| peer);
        let client = Client::find(&headers, peer, &context.config);
        let places = client.0.map(|ip| context.geoip.properties(ip));
        for (key, value) in places.into_iter().flatten() {
            let given = subject.person_properties.entry(key).or_insert(Value::Null);
            if given.is_null() {
                *given = value;
            }
        }
    }
    let definitions = store().definitions(&context, &team, deadline).await;
    let definitions = definitions.map_err(SdkError::unavailable)?;
    let only_surveys = parameter("only_evaluate_survey_feature_flags");
    let only_surveys = only_surveys.is_some_and(|only| only == "true" || only == "1");
    let selection = request.select(&definitions, &headers, only_surveys);
    let needs = evaluate::needs(&definitions, &selection, &subject);
    let postgres = &context.postgres;
    let stored =
        store::read_stored(postgres, team.id, &definitions, &subject, &needs, deadline).await;
    // The older answers cannot say that a flag failed: it would just be off.
    if stored.unread.is_some() && !matches!(shape, Shape::V2 | Shape::V4) {
        return Err(SdkError::NotReady);
    }
    let settings = settings(&team);
    let evaluation = evaluate::evaluate(
        &definitions,
        &selection,
        &subject,
        &needs,
        &stored,
        settings,
    );
    let config = config(definitions.has_enabled);
    Ok(answer(config.as_ref(), Some((&*definitions, &evaluation))))
}

pub fn settings(team: &Team) -> Settings {
    Settings {
        timezone: team.timezone.parse().unwrap_or_default(),
        now: Utc::now(),
        // PostHog's defaults. SDKs do not know the other values yet.
        explicit_exact: false,
        null_counts_as_not_set: false,
    }
}

/// `false` makes posthog-js skip flags, so in doubt a team has some.
async fn has_flags(context: &Context, team: &Team, deadline: Deadline) -> bool {
    match store().definitions(context, team, deadline).await {
        Ok(definitions) => definitions.has_enabled,
        Err(_) => true,
    }
}

fn is_secret_key(headers: &HeaderMap) -> bool {
    let value = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok());
    value.is_some_and(|value| {
        value
            .trim_start_matches("Bearer")
            .trim()
            .starts_with("phs_")
    })
}

/// Checks the key of a server SDK. A secret key has its own team, a personal
/// key needs the public token of one.
async fn authorize(
    context: &Context,
    headers: &HeaderMap,
    token: Option<&str>,
    deadline: Deadline,
) -> Result<TeamAccess, SdkError> {
    let secret = is_secret_key(headers);
    let token = token.filter(|_| !secret);
    let access = context
        .auth
        .sdk(headers, token, Scope::read("feature_flag"));
    deadline.wait(access).await.map_err(|error| match error {
        ApiError::NotAuthenticated | ApiError::NotFound if secret => SdkError::UnknownSecretKey,
        ApiError::NotAuthenticated | ApiError::NotFound => SdkError::UnknownPersonalKey,
        ApiError::Forbidden | ApiError::Refused(_) => SdkError::NoScope,
        other => SdkError::unavailable(other),
    })
}

/// The token of the query, if there is one.
fn token_of(query: &HashMap<String, String>) -> Option<&str> {
    let mut names = ["token", "api_key"]
        .into_iter()
        .filter_map(|name| query.get(name));
    names.find(|token| !token.is_empty()).map(String::as_str)
}

fn is_known(headers: &HeaderMap, etag: &str) -> bool {
    let known = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|known| known.to_str().ok());
    let bare = |etag: &str| {
        etag.trim()
            .trim_start_matches("W/")
            .trim_matches('"')
            .to_owned()
    };
    known.is_some_and(|known| bare(known) == bare(etag))
}

const READ_ONLY: &str = "GET, OPTIONS, HEAD";

async fn definitions(
    State(context): State<Context>,
    Query(query): Parameters,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, SdkError> {
    match method {
        Method::GET => {}
        Method::HEAD => return Ok(empty_json()),
        _ => return Ok(not_allowed(READ_ONLY)),
    }
    if !headers.contains_key(header::AUTHORIZATION) {
        return Err(SdkError::NoCredentials);
    }
    let deadline = Deadline::default();
    let named = match token_of(&query) {
        Some(token) => Some(team_of(&context, token, deadline).await?),
        None if is_secret_key(&headers) => None,
        None => {
            let message = "The 'token' query parameter is required unless authenticating \
                           with a phs_-prefixed token.";
            return Err(SdkError::BadRequest(message.into()));
        }
    };
    let token = named.as_ref().map(|team| team.api_token.as_str());
    let access = authorize(&context, &headers, token, deadline).await?;
    if named.is_some_and(|named| named.id != access.team.id) {
        return Err(SdkError::UnknownSecretKey);
    }
    let definitions = store().local(&context, &access.team, deadline).await;
    let definitions = definitions.map_err(|error| {
        tracing::warn!(%error, "flag definitions cannot be read");
        SdkError::NotReady
    })?;
    let revalidation = [
        (header::ETAG, definitions.etag.clone()),
        (header::CACHE_CONTROL, "private, must-revalidate".to_owned()),
    ];
    Ok(match is_known(&headers, &definitions.etag) {
        true => (StatusCode::NOT_MODIFIED, revalidation).into_response(),
        false => ([JSON], revalidation, definitions.body.clone()).into_response(),
    })
}

/// The payload of a flag that is only configuration.
async fn remote_config(
    State(context): State<Context>,
    Path((project, key)): Path<(String, String)>,
    Query(query): Parameters,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, SdkError> {
    match method {
        Method::GET => {}
        Method::HEAD => return Ok(empty_json()),
        _ => return Ok(not_allowed(READ_ONLY)),
    }
    if !headers.contains_key(header::AUTHORIZATION) {
        return Err(SdkError::NoCredentials);
    }
    let deadline = Deadline::default();
    let secret = is_secret_key(&headers);
    let status = |status: StatusCode| Ok(status.into_response());
    // The key first, so that nobody without one learns which projects there are.
    let own = match secret {
        true => Some(authorize(&context, &headers, None, deadline).await?),
        false => None,
    };
    let find = async |id: TeamId| {
        let team = deadline.wait(context.teams.by_id(id)).await;
        team.map_err(SdkError::unavailable)
    };
    let team = match (token_of(&query), project.as_str()) {
        (Some(token), _) => {
            let team = deadline.wait(context.teams.by_token(token)).await;
            match team.map_err(SdkError::unavailable)? {
                Some(team) => Some(team),
                None => return status(StatusCode::UNAUTHORIZED),
            }
        }
        (None, "@current") => None,
        (None, id) => match (id.parse().map(TeamId), secret) {
            (Err(_), _) => return status(StatusCode::NOT_FOUND),
            (Ok(id), true) => find(id).await?,
            // The same as for a project that the key cannot read.
            (Ok(id), false) => Some(find(id).await?.ok_or(SdkError::UnknownPersonalKey)?),
        },
    };
    let access = match (own, team) {
        (Some(own), Some(team)) if team.id != own.team.id => return status(StatusCode::FORBIDDEN),
        (Some(_), None) if project != "@current" => return status(StatusCode::NOT_FOUND),
        (Some(own), _) => own,
        // A personal key has no team of its own.
        (None, None) => return status(StatusCode::NOT_FOUND),
        (None, Some(team)) => {
            let access = authorize(&context, &headers, Some(&team.api_token), deadline).await?;
            if team.id != access.team.id {
                return status(StatusCode::FORBIDDEN);
            }
            access
        }
    };

    // Digits are an id, even if a flag has such a key.
    let digits = !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_digit());
    let id: Option<i64> = key.parse().ok().filter(|_| digits);
    if digits && id.is_none() {
        return status(StatusCode::NOT_FOUND);
    }
    let flag = sqlx::query(
        "SELECT active, has_encrypted_payloads, filters -> 'payloads' -> 'true' AS payload \
         FROM feature_flags WHERE team_id = $1 AND deleted_at IS NULL \
         AND is_remote_configuration AND CASE WHEN $2 THEN id = $3 ELSE key = $4 END",
    );
    let flag = flag.bind(access.team.id).bind(digits).bind(id).bind(&key);
    let flag = deadline
        .wait(flag.fetch_optional(&context.postgres))
        .await
        .map_err(|error| {
            tracing::warn!(%error, "a flag payload cannot be read");
            SdkError::DatabaseUnavailable
        })?;
    let Some(flag) = flag else {
        return status(StatusCode::NOT_FOUND);
    };
    let read = |error: sqlx::Error| {
        tracing::error!(%error, "a flag payload has an unknown form");
        SdkError::DatabaseUnavailable
    };
    let payload = flag
        .try_get::<Option<Stored<Value>>, _>("payload")
        .map_err(read)?;
    let mut payload = payload.map(|Stored(payload)| payload);
    if !flag.try_get::<bool, _>("active").map_err(read)? {
        payload = Some(Value::Null);
    } else {
        if flag
            .try_get::<bool, _>("has_encrypted_payloads")
            .map_err(read)?
            && let Some(sealed) = payload.take()
        {
            let sealed = sealed.as_str().unwrap_or_default();
            payload = Some(match access.user_id {
                None => REDACTED.into(),
                Some(_) => match context.secrets.open_text(PAYLOAD_PURPOSE, sealed) {
                    Ok(plain) => plain.into(),
                    Err(error) => {
                        tracing::error!(team = %access.team.id, %error, "a payload cannot be decrypted");
                        return status(StatusCode::INTERNAL_SERVER_ERROR);
                    }
                },
            });
        }
        // As in PostHog, an empty payload is none.
        payload = payload.filter(|payload| !crate::is_falsy(payload));
    }
    let body = payload.map(|payload| payload.to_string());
    let etag = weak_etag(body.as_deref().unwrap_or_default().as_bytes());
    let known = is_known(&headers, &etag);
    let revalidation = [
        (header::ETAG, etag),
        (header::CACHE_CONTROL, "private, no-cache".to_owned()),
        (header::VARY, "Authorization".to_owned()),
    ];
    Ok(match body {
        _ if known => (StatusCode::NOT_MODIFIED, revalidation).into_response(),
        Some(body) => ([JSON], revalidation, body).into_response(),
        None => (revalidation, Body::empty()).into_response(),
    })
}

/// None is valid. The token is written into a script, so it is checked.
fn check_token(token: &str) -> Option<Response> {
    let valid = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-';
    let problem = match token {
        "" => return Some((StatusCode::UNAUTHORIZED, "Token not provided").into_response()),
        long if long.len() > MAX_TOKEN => "Token too long",
        token if !token.bytes().all(valid) => "Invalid token format",
        _ => return None,
    };
    Some((StatusCode::BAD_REQUEST, problem).into_response())
}

async fn array_config(
    State(context): State<Context>,
    Path(token): Path<String>,
    uri: Uri,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, SdkError> {
    let script = uri.path().ends_with(".js");
    let content_type = if script {
        "application/javascript"
    } else {
        "application/json"
    };
    let cached = [
        (header::CONTENT_TYPE, content_type),
        (header::CACHE_CONTROL, "public, max-age=300"),
        (header::VARY, "Origin, Referer"),
    ];
    if method == Method::HEAD {
        return Ok((cached, Body::empty()).into_response());
    }
    if let Some(problem) = check_token(&token) {
        return Ok(problem);
    }
    let deadline = Deadline::default();
    let team = match team_of(&context, &token, deadline).await {
        Err(SdkError::UnknownToken) => return Ok(StatusCode::NOT_FOUND.into_response()),
        team => team?,
    };
    let (has_flags, suppressed, surveys) = tokio::join!(
        has_flags(&context, &team, deadline),
        suppression::rules(&context, &team, deadline),
        surveys::remote_config(&context, &team),
    );
    let mut config = config::build(&team, has_flags, &suppressed, &headers);
    config.insert("surveys".into(), surveys);
    if !script {
        return Ok((cached, Value::Object(config).to_string()).into_response());
    }
    config.remove("siteApps");
    // `</script>` cannot end an inlined copy early.
    let config = Value::Object(config).to_string().replace("</", "<\\/");
    let script = format!(
        "(function() {{\n  \
           window._POSTHOG_REMOTE_CONFIG = window._POSTHOG_REMOTE_CONFIG || {{}};\n  \
           window._POSTHOG_REMOTE_CONFIG['{token}'] = {{\n    \
             config: {config},\n    \
             siteApps: []\n  \
           }}\n\
         }})();"
    );
    Ok((cached, script).into_response())
}

/// The running surveys. An unknown token has none.
async fn surveys(
    State(context): State<Context>,
    Query(query): Parameters,
    method: Method,
    body: Bytes,
) -> Result<Response, SdkError> {
    if method == Method::HEAD {
        return Ok(empty_json());
    }
    let mut token = token_of(&query).map(str::to_owned);
    if token.is_none() && method == Method::POST {
        let form = format!("http://localhost/?{}", String::from_utf8_lossy(&body));
        let form = form.parse::<reqwest::Url>().ok();
        let pairs = form.iter().flat_map(|form| form.query_pairs());
        let mut tokens = pairs.filter(|(name, _)| name == "token" || name == "api_key");
        token = tokens.next().map(|(_, token)| token.into_owned());
    }
    let token = token.unwrap_or_default();
    if let Some(problem) = check_token(&token) {
        return Ok(problem);
    }
    let deadline = Deadline::default();
    let running = match team_of(&context, &token, deadline).await {
        Err(SdkError::UnknownToken) => Arc::default(),
        team => {
            let team = team?;
            let running = deadline.wait(surveys::running(&context, &team)).await;
            running.map_err(SdkError::unavailable)?
        }
    };
    Ok(Json(json!({"surveys": *running})).into_response())
}

/// Early access features, and web experiments, of which there are none.
/// Drafts and running experiments that change pages. They come from PostHog, where people
/// make them with the toolbar. posthog-js applies them if `disable_web_experiments` is
/// false; drafts are for its preview.
async fn web_experiments(postgres: &PgPool, team: TeamId) -> Result<Vec<Value>, sqlx::Error> {
    type Row = (i64, String, DateTime<Utc>, String, Value, Option<Value>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT e.id, e.name, e.created_at, f.key, f.filters, e.variants \
         FROM experiments e JOIN feature_flags f ON f.id = e.feature_flag_id \
         WHERE e.team_id = $1 AND e.type = 'web' AND e.deleted_at IS NULL AND NOT e.archived \
         AND e.end_date IS NULL ORDER BY e.created_at DESC, e.id DESC",
    )
    .bind(team)
    .fetch_all(postgres)
    .await?;
    let shown = rows
        .into_iter()
        .map(|(id, name, created_at, key, filters, changes)| {
            let changes = changes.unwrap_or_default();
            // The shares are those of the flag, which may have changed since.
            let of_flag = filters["multivariate"]["variants"].as_array();
            let variants = of_flag
                .filter(|variants| !variants.is_empty())
                .map(|variants| {
                    let variants = variants.iter().filter_map(|variant| {
                        let key = variant["key"].as_str()?;
                        let mut shown = changes[key].as_object().cloned().unwrap_or_default();
                        let share = variant["rollout_percentage"].clone();
                        shown.insert("rollout_percentage".into(), share);
                        Some((key.to_owned(), Value::Object(shown)))
                    });
                    Value::Object(variants.collect())
                });
            json!({
                "id": id, "name": name, "created_at": created_at, "feature_flag_key": key,
                "variants": variants.unwrap_or(changes),
            })
        });
    Ok(shown.collect())
}

async fn sdk_list(
    State(context): State<Context>,
    Query(query): Parameters,
    uri: Uri,
    method: Method,
) -> Result<Response, SdkError> {
    match method {
        Method::GET | Method::HEAD => {}
        _ => return Ok(not_allowed(READ_ONLY)),
    }
    let problem = |code: &str, what: &str| {
        let detail = format!(
            "Project token {what}. You can find your project token in PostHog project settings."
        );
        let body = ErrorBody {
            r#type: "authentication_error".into(),
            code: code.into(),
            detail,
            attr: None,
        };
        Ok((StatusCode::UNAUTHORIZED, Json(body)).into_response())
    };
    let Some(token) = token_of(&query) else {
        return problem("missing_api_key", "not provided");
    };
    let team = match team_of(&context, token, Deadline::default()).await {
        Err(SdkError::UnknownToken) => return problem("invalid_api_key", "invalid"),
        team => team?,
    };
    if !uri.path().contains("early_access") {
        let found = web_experiments(&context.postgres, team.id).await;
        let experiments = found.map_err(|error| SdkError::unavailable(error.into()))?;
        return Ok(Json(json!({"experiments": experiments})).into_response());
    }
    let address = format!("http://localhost/?{}", uri.query().unwrap_or_default());
    let address = address.parse::<reqwest::Url>().ok();
    let pairs = address.iter().flat_map(|address| address.query_pairs());
    let stages = pairs.filter(|(name, _)| name == "stage");
    let mut stages: Vec<String> = stages.map(|(_, stage)| stage.into_owned()).collect();
    if stages.is_empty() {
        stages.push("beta".into());
    }
    let features = crate::early::for_sdk(&context.postgres, team.id, &stages).await;
    let features = features.map_err(|error| SdkError::unavailable(error.into()))?;
    Ok(Json(json!({"earlyAccessFeatures": features})).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_address() {
        let find = |header: &str, proxies| {
            let headers = [("x-forwarded-for".parse().unwrap(), header.parse().unwrap())];
            let peer = Some("10.0.0.1:80".parse().unwrap());
            let client = Client::sender(&headers.into_iter().collect(), peer, proxies);
            client.map(|ip| ip.to_string())
        };
        assert_eq!(find("1.1.1.1, 2.2.2.2", 0).as_deref(), Some("10.0.0.1"));
        assert_eq!(find("1.1.1.1, 2.2.2.2", 1).as_deref(), Some("2.2.2.2"));
        assert_eq!(find("1.1.1.1, 2.2.2.2", 2).as_deref(), Some("1.1.1.1"));
        assert_eq!(find("1.1.1.1, 2.2.2.2", 3), None);
        assert_eq!(find("[::1]:5", 1).as_deref(), Some("::1"));
    }

    #[tokio::test]
    async fn client_address_behind_a_tunnel() {
        let mut config = (*app_core::testing::context().config).clone();
        config.trusted_proxies = 1;
        let find = |config: &Config, sender: &str| {
            let mut headers = HeaderMap::new();
            headers.insert("x-forwarded-for", sender.parse().unwrap());
            headers.insert("cf-connecting-ip", "198.51.100.7".parse().unwrap());
            let peer = Some("10.0.0.1:80".parse().unwrap());
            Client::find(&headers, peer, config).0.unwrap().to_string()
        };
        assert_eq!(find(&config, "10.0.1.5"), "10.0.1.5", "off by default");
        config.client_ip_header = Some("CF-Connecting-IP".parse().unwrap());
        assert_eq!(find(&config, "10.0.1.5"), "198.51.100.7");
        assert_eq!(find(&config, "203.0.113.9"), "203.0.113.9");
        config.trusted_proxies = 0;
        assert_eq!(find(&config, "10.0.1.5"), "10.0.0.1", "nobody says who");
    }
}
