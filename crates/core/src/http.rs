//! What the endpoints of our own API share: how they read requests and answer lists.

use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request};
use axum::http::request::Parts;
use axum::http::{Uri, header};
use axum::middleware::Next;
use axum::response::Response;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{Semaphore, SemaphorePermit};
use utoipa::ToSchema;
use utoipa_axum::router::{OpenApiRouter, UtoipaMethodRouter};

use crate::context::Context;
use crate::error::ApiError;

const MAX_DEPTH: usize = 100;
const KIB: usize = 1024;
/// The JSON of one request may take this once it is read. The filters of a large dashboard take
/// 20 times their text, and 2 MB of the smallest values 90 times.
const MOST: usize = 64 * 1024 * KIB;
/// The same for all requests with a session or a key together, in KiB. The app has 768 MB in
/// deploy/compose.yml.
static MEMBERS: Semaphore = Semaphore::const_new(96 * 1024);
/// And for all others, who can only use this up for each other.
static STRANGERS: Semaphore = Semaphore::const_new(32 * 1024);

/// What the JSON of a request takes, until its answer is ready. The server gives one to each
/// request, since a handler can wait for a database while it has the values.
#[derive(Clone)]
pub struct Held {
    room: &'static Semaphore,
    place: Arc<Mutex<Option<SemaphorePermit<'static>>>>,
}

impl Held {
    /// `is_known`: the session or the key of the request was checked.
    pub fn new(is_known: bool) -> Self {
        Self {
            room: if is_known { &MEMBERS } else { &STRANGERS },
            place: Arc::default(),
        }
    }
}

/// Whether there is memory for the JSON of a request. Call this when all of it is there, so
/// that a slow client takes nothing, and before it is read.
pub fn check_room(held: Option<&Held>, body: &[u8]) -> Result<(), ApiError> {
    let invalid = |detail: &str| ApiError::Invalid {
        code: "parse_error",
        detail: detail.into(),
        attr: None,
    };
    let text = std::str::from_utf8(body);
    let text = text.map_err(|_| invalid("The body is not valid UTF-8."))?;
    let weight = crate::json::weight(text);
    if weight > MOST {
        return Err(invalid("The JSON has too many values. Send less at once."));
    }
    let Some(held) = held else {
        return Ok(());
    };
    let size = u32::try_from(weight.div_ceil(KIB)).unwrap_or(u32::MAX);
    let mut place = held.place.lock().unwrap_or_else(PoisonError::into_inner);
    // A layer and a handler can both weigh the same body, which needs its place only once.
    *place = None;
    *place = Some(held.room.try_acquire_many(size).map_err(|_| {
        let detail = "The server is busy. Try again in a moment.";
        ApiError::Unavailable(detail.into())
    })?);
    Ok(())
}

/// Calls [`check_room`] for routes whose handlers read their JSON with [`axum::Json`]. A layer.
pub async fn weigh_json(request: Request, next: Next) -> Result<Response, ApiError> {
    let kind = request.headers().get(header::CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
    // Axum takes it in any case.
    if !kind.to_ascii_lowercase().contains("json") {
        return Ok(next.run(request).await);
    }
    let held = request.extensions().get::<Held>().cloned();
    let (parts, body) = request.into_parts();
    let body = Bytes::from_request(Request::from_parts(parts.clone(), body), &()).await;
    let body = body.map_err(|error| ApiError::Invalid {
        code: "parse_error",
        detail: error.body_text(),
        attr: None,
    })?;
    check_room(held.as_ref(), &body)?;
    Ok(next.run(Request::from_parts(parts, body.into())).await)
}

/// PostHog's paths end in a slash. Both forms work, the one without is documented.
pub fn with_slash(
    router: OpenApiRouter<Context>,
    endpoints: UtoipaMethodRouter<Context>,
) -> OpenApiRouter<Context> {
    let path = endpoints.1.paths.keys().next().map(|p| format!("{p}/"));
    let methods = endpoints.2.clone();
    let router = router.routes(endpoints);
    match path {
        Some(path) => router.route(&path, methods),
        None => router,
    }
}

/// A JSON body. What is wrong with it is told in the usual format.
pub struct Input<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Input<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let invalid = |detail: String| ApiError::Invalid {
            code: "parse_error",
            detail,
            attr: None,
        };
        let held = request.extensions().get::<Held>().cloned();
        let body = Bytes::from_request(request, state).await;
        let body = body.map_err(|error| invalid(error.body_text()))?;
        check_room(held.as_ref(), &body)?;
        let value: Value = serde_json::from_slice(&body)
            .map_err(|error| invalid(format!("JSON parse error - {error}")))?;
        if !is_storable(&value, MAX_DEPTH) {
            return Err(invalid(
                "The JSON is nested too deeply or has null characters.".into(),
            ));
        }
        let value = T::deserialize(value).map_err(|error| invalid(error.to_string()))?;
        Ok(Self(value))
    }
}

/// Postgres cannot store the character 0.
fn is_storable(value: &Value, depth: usize) -> bool {
    let is_text = |text: &str| !text.contains('\0');
    match value {
        Value::String(text) => is_text(text),
        Value::Array(items) => depth > 0 && items.iter().all(|v| is_storable(v, depth - 1)),
        Value::Object(items) => {
            let mut items = items.iter();
            depth > 0 && items.all(|(key, v)| is_text(key) && is_storable(v, depth - 1))
        }
        _ => true,
    }
}

/// Path parameters. One of another form names nothing.
pub struct Params<T>(pub T);

impl<T: DeserializeOwned + Send, S: Send + Sync> FromRequestParts<S> for Params<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let path = Path::from_request_parts(parts, state).await;
        path.map(|Path(path)| Self(path))
            .map_err(|_| ApiError::NotFound)
    }
}

pub struct QueryOf<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequestParts<S> for QueryOf<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        if parts.uri.query().is_some_and(|query| query.contains("%00")) {
            return Err(ApiError::invalid(
                "query",
                "Null characters are not allowed.",
            ));
        }
        let query = Query::from_request_parts(parts, state).await;
        let query = query.map_err(|error| ApiError::invalid("query", error.body_text()))?;
        Ok(Self(query.0))
    }
}

/// One page of a list.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Page<T> {
    pub count: i64,
    /// Address of the next page.
    pub next: Option<String>,
    pub previous: Option<String>,
    pub results: Vec<T>,
}

#[derive(Debug, Clone, Copy)]
pub struct PageQuery {
    pub limit: i64,
    pub offset: i64,
}

impl PageQuery {
    /// 100 rows if nothing is said, and at most 1,000.
    pub fn new(limit: Option<i64>, offset: Option<i64>) -> Result<Self, ApiError> {
        let offset = offset.unwrap_or(0);
        if !(0..=1_000_000_000).contains(&offset) {
            let detail = "Must be between 0 and 1000000000.";
            return Err(ApiError::invalid("offset", detail));
        }
        let limit = limit.filter(|limit| *limit > 0).unwrap_or(100).min(1_000);
        Ok(Self { limit, offset })
    }

    pub fn answer<T>(&self, context: &Context, uri: &Uri, count: i64, results: Vec<T>) -> Page<T> {
        let link = |offset: i64| {
            let address = format!("{}{uri}", context.config.public_url.trim_end_matches('/'));
            let mut address: reqwest::Url = address.parse().ok()?;
            let pairs = address.query_pairs().into_owned();
            let pairs: Vec<_> = pairs
                .filter(|(name, _)| name != "limit" && name != "offset")
                .collect();
            let limit = self.limit.to_string();
            let mut query = address.query_pairs_mut();
            query
                .clear()
                .extend_pairs(pairs)
                .append_pair("limit", &limit);
            if offset > 0 {
                query.append_pair("offset", &offset.to_string());
            }
            drop(query);
            Some(address.to_string())
        };
        let next = self.offset + self.limit;
        let previous = self.offset > 0;
        Page {
            count,
            next: (next < count).then(|| link(next)).flatten(),
            previous: previous
                .then(|| link((self.offset - self.limit).max(0)))
                .flatten(),
            results,
        }
    }
}

/// `term` anywhere in the text, for `ILIKE`.
pub fn contains_pattern(term: &str) -> String {
    let mut pattern = String::from("%");
    for c in term.chars() {
        if matches!(c, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

/// What the copy from PostHog lost of an insight, as a part of `SELECT`: null, or a list of
/// `{path, message}`. With a part missing the numbers can be wrong, so whoever shows them
/// says so. The argument is the name of the table `insights` in the statement. The list is
/// empty for insights that were copied before it was kept.
#[macro_export]
macro_rules! import_loss {
    ($insight:literal) => {
        concat!(
            "(CASE WHEN ",
            $insight,
            ".imported_filters->>'outcome' IN ('kept_only', 'failed') THEN coalesce(",
            $insight,
            ".imported_filters->'lost', '[]') END)"
        )
    };
}

/// Whoever made or changed something, as a part of `SELECT`. The argument is the column
/// with the id of the user.
#[macro_export]
macro_rules! user_json {
    ($id:literal) => {
        concat!(
            "(SELECT jsonb_build_object('id', u.id, 'uuid', u.uuid, 'distinct_id', u.uuid, ",
            "'first_name', u.name, 'last_name', '', 'email', u.email) ",
            "FROM users u WHERE u.id = ",
            $id,
            ")"
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_of_requests_has_a_limit_and_a_room() {
        let small = |bytes: usize| format!("[{}0]", r#"{"":1},"#.repeat(bytes / 7));
        // Text takes about what it is long. The file of a cohort can have 20 MB.
        let long = format!(r#"{{"csv":"{}"}}"#, "a".repeat(20 << 20));
        check_room(None, long.as_bytes()).unwrap();
        let error = check_room(None, small(1 << 20).as_bytes()).unwrap_err();
        assert!(matches!(error, ApiError::Invalid { .. }), "{error}");
        assert!(check_room(None, b"[\"\xff\"]").is_err());

        // Together they get no more than there is, until the first is done. Strangers cannot use
        // up what members have.
        let body = small(64 << 10);
        let fit = |held: &Held| check_room(Some(held), body.as_bytes()).is_ok();
        let held: Vec<_> = (0..50).map(|_| Held::new(false)).collect();
        let count = held.iter().filter(|held| fit(held)).count();
        assert!((3..10).contains(&count), "{count}");
        assert!(fit(&Held::new(true)));
        assert!(!fit(&Held::new(false)));
        drop(held);
        assert!(fit(&Held::new(false)));

        // One that needs most of it can be weighed twice.
        let (held, body) = (Held::new(false), small(200 << 10));
        check_room(Some(&held), body.as_bytes()).unwrap();
        check_room(Some(&held), body.as_bytes()).unwrap();
    }
}
