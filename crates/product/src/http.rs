//! Parts that all endpoints use.

use std::sync::Arc;

use app_core::activity::{self, Entry};
use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::http::{Held, check_room};
use app_core::ids::{TeamId, UserId};
use app_core::teams::Team;
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Uri};
use bytes::Bytes;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, PgPool};
use utoipa_axum::router::{OpenApiRouter, UtoipaMethodRouter};

/// Adds the endpoints, also without the slash at the end and below
/// `/api/environments/`, which PostHog's own tools use for the same.
pub fn add(
    router: OpenApiRouter<Context>,
    endpoints: UtoipaMethodRouter<Context>,
) -> OpenApiRouter<Context> {
    let path = endpoints.1.paths.keys().next().cloned().unwrap_or_default();
    let methods = endpoints.2.clone();
    let mut router = router.routes(endpoints);
    let other = path.replacen("/api/projects/", "/api/environments/", 1);
    let mut paths = vec![path.trim_end_matches('/').to_owned()];
    if other != path {
        paths.extend([other.trim_end_matches('/').to_owned(), other]);
    }
    for path in paths {
        router = router.route(&path, methods.clone());
    }
    router
}

/// A JSON object.
pub struct Body(pub Map<String, Value>);

impl<S: Send + Sync> FromRequest<S> for Body {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let invalid = |detail: &str| ApiError::Invalid {
            code: "parse_error",
            detail: detail.into(),
            attr: None,
        };
        let held = request.extensions().get::<Held>().cloned();
        let body = Bytes::from_request(request, state).await;
        let body = body.map_err(|error| invalid(&error.body_text()))?;
        check_room(held.as_ref(), &body)?;
        if body.is_empty() {
            return Ok(Self(Map::new()));
        }
        let value: Value =
            serde_json::from_slice(&body).map_err(|error| invalid(&error.to_string()))?;
        if has_null_character(&value) {
            return Err(invalid("The JSON has null characters."));
        }
        match value {
            Value::Object(map) => Ok(Self(map)),
            _ => Err(invalid("A JSON object is needed.")),
        }
    }
}

/// Postgres cannot store them.
fn has_null_character(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains('\0'),
        Value::Array(items) => items.iter().any(has_null_character),
        Value::Object(items) => items
            .iter()
            .any(|(key, item)| key.contains('\0') || has_null_character(item)),
        _ => false,
    }
}

/// Fields of a body. `None`: not in it, so it stays as it is.
impl Body {
    pub fn text(&self, key: &str, max: usize) -> Result<Option<String>, ApiError> {
        match self.0.get(key) {
            None => Ok(None),
            Some(Value::Null) => Ok(Some(String::new())),
            Some(Value::String(text)) if text.chars().count() <= max => Ok(Some(text.clone())),
            Some(Value::String(_)) => {
                let detail = format!("Ensure this field has no more than {max} characters.");
                Err(ApiError::invalid(key, detail))
            }
            Some(_) => Err(ApiError::invalid(key, "Not a valid string.")),
        }
    }

    pub fn flag(&self, key: &str) -> Result<Option<bool>, ApiError> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(flag)) => Ok(Some(*flag)),
            Some(_) => Err(ApiError::invalid(key, "Must be a valid boolean.")),
        }
    }

    /// Null is an empty object.
    pub fn object(&self, key: &str) -> Result<Option<Value>, ApiError> {
        match self.0.get(key) {
            None => Ok(None),
            Some(Value::Null) => Ok(Some(json!({}))),
            Some(value @ Value::Object(_)) => Ok(Some(value.clone())),
            Some(_) => Err(ApiError::invalid(key, "Must be an object.")),
        }
    }

    pub fn tags(&self) -> Result<Option<Vec<String>>, ApiError> {
        let Some(tags) = self.0.get("tags").filter(|tags| !tags.is_null()) else {
            return Ok(None);
        };
        let items = tags.as_array().map(|items| {
            let texts = items.iter().map(|item| item.as_str());
            texts
                .map(|text| text.map(|text| text.trim().to_lowercase()))
                .collect::<Option<Vec<_>>>()
        });
        let Some(Some(mut tags)) = items else {
            return Err(ApiError::invalid("tags", "A list of names is needed."));
        };
        tags.retain(|tag| !tag.is_empty());
        tags.sort();
        tags.dedup();
        if tags.len() > 100 || tags.iter().any(|tag| tag.chars().count() > 255) {
            return Err(ApiError::invalid(
                "tags",
                "Too many tags, or one is too long.",
            ));
        }
        Ok(Some(tags))
    }

    pub fn ids(&self, key: &str) -> Result<Option<Vec<i64>>, ApiError> {
        let Some(ids) = self.0.get(key).filter(|ids| !ids.is_null()) else {
            return Ok(None);
        };
        let ids = ids.as_array().map(|ids| ids.iter().map(Value::as_i64));
        match ids.map(Iterator::collect::<Option<Vec<_>>>) {
            Some(Some(ids)) if ids.len() <= 1000 => Ok(Some(ids)),
            _ => Err(ApiError::invalid(key, "A list of ids is needed.")),
        }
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
        let query = Query::from_request_parts(parts, state).await;
        let query = query.map_err(|error| ApiError::invalid("query", error.body_text()))?;
        Ok(Self(query.0))
    }
}

/// Who asks, and for what.
pub struct Access {
    /// The environment in the address. Its data is queried.
    pub team: Arc<Team>,
    /// The environment that has the insights and dashboards: child environments show
    /// those of the project's main one.
    pub owner: TeamId,
    pub user: Option<UserId>,
}

pub async fn access(
    context: &Context,
    headers: &HeaderMap,
    team: i64,
    scope: Scope,
) -> Result<Access, ApiError> {
    let access = context.auth.team(headers, TeamId(team), scope).await?;
    let owner = sqlx::query_scalar(
        "SELECT id FROM teams WHERE project_id = $1 ORDER BY id <> project_id, id LIMIT 1",
    );
    let owner = owner
        .bind(access.team.project_id)
        .fetch_optional(&context.postgres)
        .await?;
    Ok(Access {
        owner: owner.unwrap_or(access.team.id),
        team: access.team,
        user: access.user_id,
    })
}

/// Which part of a list.
#[derive(Clone, Copy)]
pub struct Window {
    pub limit: i64,
    pub offset: i64,
}

impl Window {
    pub fn new(limit: Option<i64>, offset: Option<i64>) -> Result<Self, ApiError> {
        let offset = offset.unwrap_or(0);
        if !(0..=1_000_000_000).contains(&offset) {
            return Err(ApiError::invalid("offset", "Not a valid offset."));
        }
        let limit = limit.filter(|limit| *limit > 0).unwrap_or(100).min(500);
        Ok(Self { limit, offset })
    }

    /// A page as PostHog gives it.
    pub fn page(self, context: &Context, uri: &Uri, count: i64, results: Vec<Value>) -> Value {
        let link = |offset: i64| {
            let pairs = form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes());
            let pairs = pairs.filter(|(name, _)| name != "limit" && name != "offset");
            let mut query = form_urlencoded::Serializer::new(String::new());
            query.extend_pairs(pairs);
            query.append_pair("limit", &self.limit.to_string());
            query.append_pair("offset", &offset.to_string());
            let base = context.config.public_url.trim_end_matches('/');
            format!("{base}{}?{}", uri.path(), query.finish())
        };
        let next = self.offset + self.limit;
        json!({
            "count": count,
            "next": (next < count).then(|| link(next)),
            "previous": (self.offset > 0).then(|| link((self.offset - self.limit).max(0))),
            "results": results,
        })
    }
}

/// A pattern for `ILIKE`.
pub fn contains(text: &str) -> String {
    let mut pattern = String::from("%");
    for character in text.trim().chars() {
        if matches!(character, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern + "%"
}

/// The user with this id as JSON, in PostHog's form.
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
pub(crate) use user_json;

/// Writes to the history. Only names of fields: their values can be customer data.
pub async fn log(
    connection: &mut PgConnection,
    access: &Access,
    (scope, id): (&str, i64),
    action: &str,
    name: &str,
    changed: &[&str],
) -> Result<(), ApiError> {
    let change = |field| json!({"type": scope, "action": "changed", "field": field});
    let changes: Vec<_> = changed.iter().map(change).collect();
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.owner),
        user: access.user,
        scope,
        item: &id.to_string(),
        action,
        detail: json!({"name": name, "changes": changes}),
    };
    Ok(activity::record(connection, entry).await?)
}

/// The newest entries of the history first.
pub async fn history(
    postgres: &PgPool,
    access: &Access,
    scope: &str,
    item: Option<i64>,
    query: &HistoryQuery,
) -> Result<Value, ApiError> {
    const FIND: &str = concat!(
        "SELECT count(*) OVER (), jsonb_build_object('id', a.id::text, 'user', ",
        user_json!("a.user_id"),
        ", 'activity', a.action, 'scope', a.scope, 'item_id', a.item_id, 'detail', a.detail,
            'created_at', a.created_at)
         FROM activity_log a WHERE a.organization_id = $1 AND a.team_id = $2 AND a.scope = $3
            AND ($4::text IS NULL OR a.item_id = $4)
         ORDER BY a.id DESC LIMIT $5 OFFSET $6"
    );
    let limit = query.limit.unwrap_or(20).clamp(1, 100);
    let page = query.page.unwrap_or(1).clamp(1, 100_000);
    let rows: Vec<(i64, Value)> = sqlx::query_as(FIND)
        .bind(access.team.organization_id)
        .bind(access.owner)
        .bind(scope)
        .bind(item.map(|id| id.to_string()))
        .bind(limit)
        .bind((page - 1) * limit)
        .fetch_all(postgres)
        .await?;
    let total = rows.first().map_or(0, |(total, _)| *total);
    let results: Vec<_> = rows.into_iter().map(|(_, entry)| entry).collect();
    let next = (page * limit < total).then(|| format!("?page={}&limit={limit}", page + 1));
    Ok(json!({"results": results, "next": next, "previous": null, "total_count": total}))
}

#[derive(serde::Deserialize)]
pub struct HistoryQuery {
    limit: Option<i64>,
    page: Option<i64>,
}
