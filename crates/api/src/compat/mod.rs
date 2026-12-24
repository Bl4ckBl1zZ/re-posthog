//! Addresses of PostHog that this server has under another name or in another form, for its
//! MCP server and for other programs that were written for it. See `docs/compat/mcp.md`.
//!
//! Each of them asks our own endpoints with the headers of the caller, so rights are
//! checked there and nowhere else. They only step in where no endpoint answers: once a real
//! one is there, it counts.

use app_ai::mcp::missing;
use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::http::{Held, check_room};
use app_core::ids::TeamId;
use axum::body::{Body, Bytes, HttpBody};
use axum::extract::{Request, State};
use axum::http::{Extensions, HeaderMap, Method, StatusCode, header};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use http_body_util::BodyExt as _;
use serde_json::{Map, Value, json};
use tower::{Layer as _, ServiceExt as _};

use crate::accounts::body_limit;

mod destinations;
mod errors;
mod experiments;
mod facts;
mod flags;
mod log_alerts;
mod other;
mod personal;
mod query;
#[cfg(test)]
mod tests;

const MAX_BODY: usize = 4 * 1024 * 1024;
/// Of a list that is read as a whole, at a time and in all.
const PAGE: usize = 500;
const MOST: usize = 10_000;

/// The answer, or one that an endpoint of ours gave instead.
type Answer = Result<Value, Box<Response>>;

#[derive(Clone)]
struct Shared {
    /// Our own endpoints.
    modules: Router,
    /// Only a few translations look into the database themselves.
    context: Option<Context>,
}

/// Puts the translations around `router`. `modules` has the endpoints that they ask.
pub(crate) fn with(router: Router, modules: Router, context: Option<Context>) -> Router {
    let shared = Shared { modules, context };
    Router::new().fallback_service(from_fn_with_state(shared, answer).layer(router))
}

/// A request to one of the addresses, with what the translations need of it.
struct Asked {
    modules: Router,
    context: Option<Context>,
    headers: HeaderMap,
    extensions: Extensions,
    method: Method,
    query: Vec<(String, String)>,
    /// The body as JSON, or null.
    body: Value,
}

async fn answer(State(shared): State<Shared>, request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    let Some(place) = Place::new(&path) else {
        return next.run(request).await;
    };
    let is_known = plan(request.method(), &place).is_some();
    let product = place.product();
    // Recordings are no query here. PostHog's server asks for them like that.
    let size = HttpBody::size_hint(request.body()).upper();
    let may_be_recordings = request.method() == Method::POST
        && matches!(place.owner, Owner::Project(_))
        && place.rest == ["query"]
        && size.is_some_and(|size| size <= 64 * 1024);
    if !is_known && product.is_none() && !may_be_recordings {
        return next.run(request).await;
    }
    let (head, body) = request.into_parts();
    let limit = match HttpBody::is_end_stream(&body) {
        true => 0,
        false => body_limit(&head.extensions, &head.headers, MAX_BODY).await,
    };
    let Ok(body) = axum::body::to_bytes(body, limit).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let again = Request::from_parts(head.clone(), Body::from(body.clone()));
    let first = next.run(again).await;
    let is_missing = [StatusCode::NOT_FOUND, StatusCode::METHOD_NOT_ALLOWED];
    let is_recordings = may_be_recordings
        && first.status() == StatusCode::BAD_REQUEST
        && read(&body)["query"]["kind"] == "RecordingsQuery";
    let (first, is_other_address) = misread(first).await;
    if !is_missing.contains(&first.status()) && !is_recordings && !is_other_address {
        return first;
    }
    // Small values take many times the memory of their text. Handlers weigh what they read, and
    // so far none has.
    if !body.is_empty()
        && let Err(error) = check_room(head.extensions.get::<Held>(), &body)
    {
        return error.into_response();
    }
    let query = axum::extract::Query::<Vec<(String, String)>>::try_from_uri(&head.uri);
    let asked = Asked {
        modules: shared.modules,
        context: shared.context,
        headers: head.headers,
        extensions: head.extensions,
        method: head.method,
        query: query.map(|query| query.0).unwrap_or_default(),
        body: read(&body),
    };
    if is_recordings && let Owner::Project(team) = place.owner {
        return match query::recordings(&asked, team).await {
            Ok(answer) => Json(answer).into_response(),
            Err(response) => *response,
        };
    }
    let Some(plan) = plan(&asked.method, &place) else {
        return match product {
            Some(product) => not_here(&asked, product).await,
            None => first,
        };
    };
    match asked.run(plan).await {
        Ok(answer) => Json(answer).into_response(),
        Err(response) => *response,
    }
}

/// Whether an endpoint of ours took a word in the address for an id, which it is not:
/// `issues/tag_definitions/` looks like `issues/{id}/`. The router then answers in plain text.
async fn misread(answer: Response) -> (Response, bool) {
    let is_text = answer.headers().get(header::CONTENT_TYPE);
    let is_text = is_text.is_some_and(|kind| kind.as_bytes().starts_with(b"text/plain"));
    if answer.status() != StatusCode::BAD_REQUEST || !is_text {
        return (answer, false);
    }
    let (head, body) = answer.into_parts();
    let body = axum::body::to_bytes(body, 64 * 1024).await;
    let body = body.unwrap_or_default();
    let is_other = body.starts_with(b"Invalid URL");
    (Response::from_parts(head, Body::from(body)), is_other)
}

fn read(body: &Bytes) -> Value {
    serde_json::from_slice(body).unwrap_or_default()
}

/// Strangers learn nothing, not even this.
async fn not_here(asked: &Asked, product: &str) -> Response {
    if let Err(refused) = asked.get("/api/users/@me/").await
        && refused.status() == StatusCode::UNAUTHORIZED
    {
        return *refused;
    }
    let detail = format!("This server does not have {product}.");
    *refuse(StatusCode::NOT_FOUND, "product_not_available", &detail)
}

fn refuse(status: StatusCode, code: &str, detail: &str) -> Box<Response> {
    let body = json!({"type": "invalid_request", "code": code, "detail": detail, "attr": null});
    Box::new((status, Json(body)).into_response())
}

fn invalid(attr: &str, detail: &str) -> Box<Response> {
    let body = json!({"type": "validation_error", "code": "invalid_input", "detail": detail,
        "attr": attr});
    Box::new((StatusCode::BAD_REQUEST, Json(body)).into_response())
}

fn refused(error: ApiError) -> Box<Response> {
    Box::new(error.into_response())
}

fn not_found() -> Box<Response> {
    refuse(StatusCode::NOT_FOUND, "not_found", "Not found.")
}

/// Where an address points: into a project, an organisation or neither, and then further.
#[derive(Debug, PartialEq)]
struct Place<'a> {
    owner: Owner<'a>,
    rest: Vec<&'a str>,
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Owner<'a> {
    Project(&'a str),
    Organization(&'a str),
    /// What belongs to the caller. `rest` has the whole path then.
    Caller,
}

impl<'a> Place<'a> {
    fn new(path: &'a str) -> Option<Self> {
        let mut parts = path.strip_prefix("/api/")?.trim_end_matches('/').split('/');
        let mut rest = parts.clone();
        let owner = match parts.next()? {
            "projects" | "environments" => Owner::Project(parts.next()?),
            "organizations" => Owner::Organization(parts.next()?),
            "reminders" | "user_home_settings" | "billing" | "llm_analytics" => Owner::Caller,
            _ => return None,
        };
        if owner != Owner::Caller {
            rest = parts;
        }
        let rest: Vec<_> = rest.collect();
        // A part that is empty or only dots would be another address for our own router.
        let is_odd = rest.iter().any(|part| part.trim_matches('.').is_empty());
        (!rest.is_empty() && !is_odd).then_some(Self { owner, rest })
    }

    fn product(&self) -> Option<&'static str> {
        missing::address(&self.rest)
    }
}

/// What answers an address.
#[derive(Debug, PartialEq)]
enum Plan {
    Flags(String, flags::Plan),
    Errors(String, errors::Plan),
    Destinations(String, destinations::Plan),
    Query(String, query::Plan),
    LogAlerts(String, log_alerts::Plan),
    Experiments(String, experiments::Plan),
    Facts(String, facts::Plan),
    Personal(String, personal::Plan),
    Other(String, other::Plan),
    Organization(String, other::Shared),
    Own(personal::Own),
}

fn plan(method: &Method, place: &Place) -> Option<Plan> {
    let rest = place.rest.as_slice();
    match place.owner {
        Owner::Caller => personal::own(method, rest).map(Plan::Own),
        Owner::Organization(id) => {
            other::shared(method, rest).map(|plan| Plan::Organization(id.into(), plan))
        }
        Owner::Project(id) => {
            let own = || id.to_owned();
            let found = flags::plan(method, rest).map(|plan| Plan::Flags(own(), plan));
            let found = found
                .or_else(|| errors::plan(method, rest).map(|plan| Plan::Errors(own(), plan)))
                .or_else(|| {
                    destinations::plan(method, rest).map(|plan| Plan::Destinations(own(), plan))
                });
            let found = found
                .or_else(|| log_alerts::plan(method, rest).map(|plan| Plan::LogAlerts(own(), plan)))
                .or_else(|| {
                    experiments::plan(method, rest).map(|plan| Plan::Experiments(own(), plan))
                })
                .or_else(|| facts::plan(method, rest).map(|plan| Plan::Facts(own(), plan)))
                .or_else(|| personal::plan(method, rest).map(|plan| Plan::Personal(own(), plan)));
            found
                .or_else(|| query::plan(method, rest).map(|plan| Plan::Query(own(), plan)))
                .or_else(|| other::plan(method, rest).map(|plan| Plan::Other(own(), plan)))
        }
    }
}

/// Whether a translation answers this address.
#[cfg(test)]
fn knows(method: &str, path: &str) -> bool {
    let method = Method::from_bytes(method.as_bytes()).unwrap_or_default();
    Place::new(path).is_some_and(|place| plan(&method, &place).is_some())
}

impl Asked {
    async fn run(&self, plan: Plan) -> Answer {
        match plan {
            Plan::Flags(team, plan) => flags::run(self, &team, plan).await,
            Plan::Errors(team, plan) => errors::run(self, &team, plan).await,
            Plan::Destinations(team, plan) => destinations::run(self, &team, plan).await,
            Plan::Query(team, plan) => query::run(self, &team, plan).await,
            Plan::LogAlerts(team, plan) => log_alerts::run(self, &team, plan).await,
            Plan::Experiments(team, plan) => experiments::run(self, &team, plan).await,
            Plan::Facts(team, plan) => facts::run(self, &team, plan).await,
            Plan::Personal(team, plan) => personal::run(self, &team, plan).await,
            Plan::Own(plan) => personal::run_own(self, plan).await,
            Plan::Other(team, plan) => other::run(self, &team, plan).await,
            Plan::Organization(id, plan) => other::run_shared(self, &id, plan).await,
        }
    }

    /// The database, and what the caller may do in this project. For the few translations that
    /// no endpoint of ours can answer.
    async fn access(
        &self,
        team: &str,
        scope: Scope,
    ) -> Result<(&Context, TeamAccess), Box<Response>> {
        let context = self.context.as_ref().ok_or_else(not_found)?;
        let team = match team {
            "@current" => context
                .auth
                .own_team(&self.headers)
                .await
                .map_err(refused)?,
            team => TeamId(team.parse().map_err(|_| not_found())?),
        };
        let access = context.auth.team(&self.headers, team, scope).await;
        Ok((context, access.map_err(refused)?))
    }

    /// The project that the caller works in, for addresses that name none.
    async fn own_team(&self) -> Result<String, Box<Response>> {
        let context = self.context.as_ref().ok_or_else(not_found)?;
        let team = context.auth.own_team(&self.headers).await;
        Ok(team.map_err(refused)?.0.to_string())
    }

    /// Rows of a query in HogQL. `filters` stands for `{filters}` in it.
    async fn sql(
        &self,
        team: &str,
        query: &str,
        values: Value,
        filters: Value,
    ) -> Result<Vec<Vec<Value>>, Box<Response>> {
        let node = json!({"kind": "HogQLQuery", "query": query, "values": values,
            "filters": filters});
        let path = format!("/api/environments/{team}/query/");
        let answer = self.post(&path, json!({"query": node})).await?;
        let rows = rows(answer).into_iter().map(|row| match row {
            Value::Array(cells) => cells,
            other => vec![other],
        });
        Ok(rows.collect())
    }

    /// A value from the address.
    fn given(&self, name: &str) -> Option<&str> {
        let mut all = self.query.iter();
        let found = all.find(|(key, _)| key == name)?;
        Some(found.1.as_str()).filter(|value| !value.is_empty())
    }

    fn number(&self, name: &str, usual: usize) -> usize {
        let given = self.given(name).and_then(|value| value.parse().ok());
        given.unwrap_or(usual)
    }

    /// The query of the address again, for the one that is asked instead.
    fn again(&self, path: &str) -> String {
        let pairs = self.query.iter();
        let pairs = pairs.map(|(name, value)| format!("{}={}", encoded(name), encoded(value)));
        match pairs.collect::<Vec<_>>() {
            pairs if pairs.is_empty() => path.to_owned(),
            pairs => format!("{path}?{}", pairs.join("&")),
        }
    }

    async fn get(&self, path: &str) -> Answer {
        self.ask(Method::GET, path, None).await
    }

    /// All rows of a list that comes in pages.
    async fn all(&self, path: &str) -> Result<Vec<Value>, Box<Response>> {
        let mut all = Vec::new();
        loop {
            let answer = self
                .get(&format!("{path}?limit={PAGE}&offset={}", all.len()))
                .await?;
            let more = rows(answer);
            let is_last = more.len() < PAGE;
            all.extend(more);
            if is_last || all.len() >= MOST {
                return Ok(all);
            }
        }
    }

    async fn post(&self, path: &str, body: Value) -> Answer {
        self.ask(Method::POST, path, Some(body)).await
    }

    async fn patch(&self, path: &str, body: Value) -> Answer {
        self.ask(Method::PATCH, path, Some(body)).await
    }

    /// Asks one of our endpoints as the caller. Some have a `/` at the end and some have none.
    async fn ask(&self, method: Method, path: &str, body: Option<Value>) -> Answer {
        let first = self.once(&method, path, body.as_ref()).await?;
        let is_missing = [StatusCode::NOT_FOUND, StatusCode::METHOD_NOT_ALLOWED];
        // Endpoints say something about what they do not find, the router does not.
        let is_no_endpoint = is_missing.contains(&first.0) && first.1.is_empty();
        let (status, bytes) = match is_no_endpoint {
            true => {
                self.once(&method, &other_slash(path), body.as_ref())
                    .await?
            }
            false => first,
        };
        if status.is_success() {
            return Ok(read(&bytes));
        }
        if bytes.is_empty() {
            return Err(not_found());
        }
        let kind = [(header::CONTENT_TYPE, "application/json")];
        Err(Box::new((status, kind, bytes).into_response()))
    }

    async fn once(
        &self,
        method: &Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(StatusCode, Bytes), Box<Response>> {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(headers) = request.headers_mut() {
            *headers = self.headers.clone();
            for name in [
                header::CONTENT_LENGTH,
                header::TRANSFER_ENCODING,
                header::CONTENT_TYPE,
            ] {
                headers.remove(name);
            }
            if body.is_some() {
                let json = header::HeaderValue::from_static("application/json");
                headers.insert(header::CONTENT_TYPE, json);
            }
        }
        let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
        let Ok(mut request) = request.body(body) else {
            return Err(not_found());
        };
        *request.extensions_mut() = self.extensions.clone();
        let Ok(response) = self.modules.clone().oneshot(request).await;
        let status = response.status();
        match response.into_body().collect().await {
            Ok(body) => Ok((status, body.to_bytes())),
            Err(_) => {
                let detail = "The answer broke off.";
                Err(refuse(StatusCode::BAD_GATEWAY, "error", detail))
            }
        }
    }
}

fn other_slash(path: &str) -> String {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let path = match path.strip_suffix('/') {
        Some(path) => path.to_owned(),
        None => format!("{path}/"),
    };
    match query {
        "" => path,
        query => format!("{path}?{query}"),
    }
}

/// If this is the number that an address has as text.
fn is_number(value: &Value, text: &str) -> bool {
    value.as_i64().map(|number| number.to_string()).as_deref() == Some(text)
}

/// Only one part of a path, or one value.
fn encoded(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte.is_ascii_alphanumeric() || b"-_~".contains(&byte) {
            true => out.push(byte.into()),
            false => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A list in the form that PostHog gives them.
fn page(results: Vec<Value>) -> Value {
    json!({"count": results.len(), "next": null, "previous": null, "results": results})
}

/// A part of a list, with how many there are in all.
fn part(results: Vec<Value>, offset: usize, limit: usize) -> Value {
    let count = results.len();
    let results: Vec<_> = results.into_iter().skip(offset).take(limit).collect();
    json!({"count": count, "next": null, "previous": null, "results": results})
}

/// The rows of an answer that is a list, or has one in `results`.
fn rows(mut answer: Value) -> Vec<Value> {
    let list = match answer.is_array() {
        true => answer.take(),
        false => answer["results"].take(),
    };
    match list {
        Value::Array(rows) => rows,
        _ => vec![],
    }
}

/// Only these fields, if they are there.
fn only(value: &Value, names: &[&str]) -> Map<String, Value> {
    let fields = names.iter().filter_map(|name| {
        let field = value.get(*name)?;
        Some(((*name).to_owned(), field.clone()))
    });
    fields.collect()
}
