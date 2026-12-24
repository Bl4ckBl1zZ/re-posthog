//! Pieces that all endpoints here use.

use app_core::activity::{self, Entry};
use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::http::{Held, check_room};
use app_core::ids::TeamId;
use app_core::jobs::JobError;
use app_core::teams::Team;
use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Uri};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgExecutor};
use utoipa::ToSchema;
use utoipa_axum::router::{OpenApiRouter, UtoipaMethodRouter};

/// For `created_by` and other people in answers, like PostHog's.
macro_rules! user_json {
    ($id:literal) => {
        concat!(
            "(SELECT jsonb_build_object('id', u.id, 'uuid', u.uuid, 'distinct_id', u.uuid, ",
            "'first_name', u.name, 'last_name', '', 'email', u.email, ",
            "'is_email_verified', u.email_verified_at IS NOT NULL) ",
            "FROM users u WHERE u.id = ",
            $id,
            ")"
        )
    };
}
pub(crate) use user_json;

/// PostHog's paths end with a slash. The others work too.
pub fn with_slash(
    router: OpenApiRouter<Context>,
    endpoints: UtoipaMethodRouter<Context>,
) -> OpenApiRouter<Context> {
    let path = endpoints.1.paths.keys().next().cloned();
    let short = path.as_deref().and_then(|path| path.strip_suffix('/'));
    let router = match short {
        Some(short) => router.route(short, endpoints.2.clone()),
        None => router,
    };
    router.routes(endpoints)
}

pub async fn access(
    context: &Context,
    headers: &HeaderMap,
    team: i64,
    scope: Scope,
) -> Result<TeamAccess, ApiError> {
    context.auth.team(headers, TeamId(team), scope).await
}

/// A JSON object.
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
        // Postgres has no NUL.
        if body.windows(6).any(|part| part == br"\u0000") {
            return Err(invalid("Null characters are not allowed.".into()));
        }
        let value = serde_json::from_slice(&body);
        value.map(Self).map_err(|error| invalid(error.to_string()))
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

/// One page of a list.
#[derive(Debug, Serialize, ToSchema)]
pub struct Page<T> {
    pub count: i64,
    /// Address of the next page.
    pub next: Option<String>,
    pub previous: Option<String>,
    pub results: Vec<T>,
}

pub struct Range {
    pub limit: i64,
    pub offset: i64,
}

impl Range {
    pub fn new(limit: Option<i64>, offset: Option<i64>) -> Result<Self, ApiError> {
        let (limit, offset) = (limit.unwrap_or(100), offset.unwrap_or(0));
        if !(1..=500).contains(&limit) {
            return Err(ApiError::invalid("limit", "Must be between 1 and 500."));
        }
        if !(0..=1_000_000).contains(&offset) {
            return Err(ApiError::invalid(
                "offset",
                "Must be between 0 and 1000000.",
            ));
        }
        Ok(Self { limit, offset })
    }

    pub fn page<T>(&self, context: &Context, uri: &Uri, count: i64, results: Vec<T>) -> Page<T> {
        let link = |offset: i64| {
            let address = format!("{}{uri}", context.config.public_url);
            let mut address: reqwest::Url = address.parse().ok()?;
            let pairs: Vec<(String, String)> = address
                .query_pairs()
                .into_owned()
                .filter(|(name, _)| name != "limit" && name != "offset")
                .collect();
            address
                .query_pairs_mut()
                .clear()
                .extend_pairs(pairs)
                .append_pair("limit", &self.limit.to_string())
                .append_pair("offset", &offset.to_string());
            Some(address.to_string())
        };
        let next = self.offset + self.limit;
        let has_next = next < count;
        Page {
            count,
            next: has_next.then(|| link(next)).flatten(),
            previous: (self.offset > 0)
                .then(|| link((self.offset - self.limit).max(0)))
                .flatten(),
            results,
        }
    }
}

#[derive(Debug, sqlx::FromRow)]
pub struct Insight {
    pub id: i64,
    pub short_id: String,
    pub name: String,
    pub query: Value,
    /// What the copy from PostHog lost of it, if it did.
    pub import_loss: Option<Value>,
}

/// Of the insight `i`.
macro_rules! insight_columns {
    () => {
        concat!(
            "i.id, i.short_id, i.name, i.query, ",
            app_core::import_loss!("i"),
            " AS import_loss"
        )
    };
}
pub(crate) use insight_columns;

impl Insight {
    /// Goes with each of its numbers. What is lost stays in the app: messages can go to
    /// people who have no access.
    /// `around`: whether filters of the dashboard lost something too.
    pub fn warning(&self, around: bool) -> Option<String> {
        const TEXT: &str = "Caution: part of this insight was lost in the move from PostHog, so its \
                            numbers can be wrong. Open it to see what is missing.";
        (around || self.import_loss.is_some()).then(|| TEXT.into())
    }

    pub fn title(&self) -> &str {
        match self.name.as_str() {
            "" => "Untitled insight",
            name => name,
        }
    }
}

/// An insight that the environment shows: its own, or one of the project's main one.
pub async fn insight(
    db: impl PgExecutor<'_>,
    team: &Team,
    id: i64,
) -> Result<Option<Insight>, ApiError> {
    const FIND: &str = concat!(
        "SELECT ",
        insight_columns!(),
        " FROM insights i WHERE i.id = $1 AND i.team_id IN ($2, $3) AND i.deleted_at IS NULL"
    );
    let found = sqlx::query_as(FIND)
        .bind(id)
        .bind(team.id)
        .bind(team.project_id.0)
        .fetch_optional(db);
    Ok(found.await?)
}

/// Those of the given users who may see the project, with their addresses. The rules are
/// those for signing in: a private project, and what the organisation asks of its members.
pub async fn members(
    db: impl PgExecutor<'_>,
    team: TeamId,
    users: &[i64],
) -> Result<Vec<(i64, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT u.id, u.email FROM teams t
         JOIN projects p ON p.id = t.project_id
         JOIN organizations o ON o.id = p.organization_id
         JOIN organization_members m ON m.organization_id = o.id
         JOIN users u ON u.id = m.user_id
         WHERE t.id = $1 AND u.id = ANY($2) AND u.is_active
             AND (NOT p.is_private OR m.level >= 8 OR EXISTS (
                 SELECT FROM project_members pm
                 WHERE pm.project_id = p.id AND pm.user_id = u.id))
             AND address_allowed(u.email, o.allowed_domains)
             AND (NOT o.enforce_2fa OR EXISTS (
                 SELECT FROM totp_devices d
                 WHERE d.user_id = u.id AND d.confirmed_at IS NOT NULL))
         ORDER BY u.id",
    )
    .bind(team)
    .bind(users)
    .fetch_all(db)
    .await
}

pub async fn log_change(
    db: &mut PgConnection,
    access: &TeamAccess,
    scope: &str,
    item: &str,
    action: &str,
    name: &str,
) -> Result<(), ApiError> {
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope,
        item,
        action,
        detail: json!({"name": name}),
    };
    Ok(activity::record(db, entry).await?)
}

/// The error of a job. Those of the database can hold values.
pub fn retry(error: impl Into<ApiError>) -> JobError {
    match error.into() {
        ApiError::Internal(source) => {
            tracing::warn!(error = %source, "a job of alerts failed");
            JobError::Retry("the database refused a statement".into())
        }
        other => JobError::Retry(other.to_string()),
    }
}

pub const PROJECT_LINK: &str = "project";

pub fn link(context: &Context, team: TeamId, path: &str) -> String {
    format!(
        "{}/{PROJECT_LINK}/{}/{path}",
        context.config.public_url, team.0
    )
}
