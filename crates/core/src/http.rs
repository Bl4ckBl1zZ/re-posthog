//! What the endpoints of our own API share: how they read requests and answer lists.

use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request};
use axum::http::Uri;
use axum::http::request::Parts;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use utoipa_axum::router::{OpenApiRouter, UtoipaMethodRouter};

use crate::context::Context;
use crate::error::ApiError;

const MAX_DEPTH: usize = 100;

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
        let body = Bytes::from_request(request, state).await;
        let body = body.map_err(|error| invalid(error.body_text()))?;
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
