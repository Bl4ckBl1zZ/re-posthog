//! Saved views: the columns, filters and order of a list, under a name.

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::{TeamId, UserId};
use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::types::Json as Stored;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{body, query, team};

const READ: Scope = Scope::read("query");
const WRITE: Scope = Scope::write("query");

/// Of one person in one list, with those of the team.
const MOST: i64 = 500;
const MOST_COLUMNS: usize = 200;
const MOST_BYTES: usize = 100_000;

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[schema(as = SavedView)]
pub(crate) struct View {
    id: Uuid,
    /// The list, such as `events`.
    context: String,
    name: String,
    /// In HogQL.
    #[schema(value_type = Vec<String>)]
    columns: Stored<Vec<String>>,
    /// What the page needs to show it again.
    #[schema(value_type = Object)]
    filters: Value,
    /// In HogQL. Null leaves the order as it is.
    #[schema(value_type = Option<Vec<String>>)]
    order_by: Option<Stored<Vec<String>>>,
    /// Everybody in the team sees it. Otherwise only its creator does.
    is_shared: bool,
    /// Only the creator can change it.
    can_edit: bool,
    /// Name of the creator.
    created_by: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Which {
    /// The list, such as `events`.
    context: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct NewView {
    context: String,
    name: String,
    columns: Vec<String>,
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    filters: Option<Value>,
    #[serde(default)]
    order_by: Option<Vec<String>>,
    #[serde(default)]
    is_shared: bool,
}

/// What is left out stays as it is.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub(crate) struct ViewChange {
    name: Option<String>,
    columns: Option<Vec<String>>,
    #[schema(value_type = Option<Object>)]
    filters: Option<Value>,
    order_by: Option<Vec<String>>,
    is_shared: Option<bool>,
}

fn check(change: &ViewChange) -> Result<(), ApiError> {
    if let Some(name) = &change.name {
        if name.trim().is_empty() {
            return Err(ApiError::invalid("name", "Give it a name."));
        }
        if name.chars().count() > 255 {
            return Err(ApiError::invalid("name", "Use at most 255 characters."));
        }
    }
    let lists = [
        ("columns", &change.columns, 1),
        ("order_by", &change.order_by, 0),
    ];
    for (attr, list, least) in lists {
        let Some(list) = list else { continue };
        let bytes: usize = list.iter().map(String::len).sum();
        if !(least..=MOST_COLUMNS).contains(&list.len()) || bytes > MOST_BYTES {
            return Err(ApiError::invalid(attr, "This list is empty or too long."));
        }
    }
    if let Some(filters) = &change.filters
        && (!filters.is_object() || filters.to_string().len() > MOST_BYTES)
    {
        let detail = "This must be an object, and not too large.";
        return Err(ApiError::invalid("filters", detail));
    }
    Ok(())
}

/// A view belongs to a person, so a secret key of the team cannot have one.
fn user(access: &TeamAccess) -> Result<UserId, ApiError> {
    access.user_id.ok_or(ApiError::Forbidden)
}

/// A name is given twice.
fn taken(error: sqlx::Error) -> ApiError {
    match error {
        sqlx::Error::Database(cause) if cause.is_unique_violation() => {
            ApiError::invalid("name", "There is already a view with this name.")
        }
        other => other.into(),
    }
}

/// With `$1` for the team and `$2` for who asks.
macro_rules! views {
    ($rest:literal) => {
        concat!(
            "SELECT view.id, view.context, view.name, view.columns, view.filters, view.order_by,
                 view.is_shared, view.created_at, view.updated_at,
                 coalesce(view.created_by = $2, false) AS can_edit, users.name AS created_by
             FROM saved_views AS view LEFT JOIN users ON users.id = view.created_by
             WHERE view.team_id = $1 AND (view.is_shared OR view.created_by = $2) AND ",
            $rest
        )
    };
}

async fn one(
    context: &Context,
    team: TeamId,
    user: Option<UserId>,
    id: Uuid,
) -> Result<View, ApiError> {
    let view = sqlx::query_as(views!("view.id = $3"));
    let view = view.bind(team).bind(user).bind(id);
    Ok(view.fetch_one(&context.postgres).await?)
}

/// Those of the team, and the own ones.
#[utoipa::path(get, path = "/api/projects/{team_id}/saved_views", operation_id = "listSavedViews",
    params(("team_id" = i64, Path), Which),
    responses((status = 200, body = Vec<View>), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn list(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
    which: Result<Query<Which>, QueryRejection>,
) -> Result<Json<Vec<View>>, ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, READ).await?;
    let which = query(which)?;
    let views = sqlx::query_as(views!(
        "view.context = $3 ORDER BY view.is_shared, lower(view.name), view.id LIMIT 1000"
    ));
    let views = views.bind(team).bind(access.user_id).bind(which.context);
    Ok(Json(views.fetch_all(&context.postgres).await?))
}

#[utoipa::path(post, path = "/api/projects/{team_id}/saved_views", operation_id = "createSavedView",
    params(("team_id" = i64, Path)), request_body = NewView,
    responses((status = 201, body = View), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn create(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
    view: Result<Json<NewView>, JsonRejection>,
) -> Result<(StatusCode, Json<View>), ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, WRITE).await?;
    let user = user(&access)?;
    let view = body(view)?;
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':');
    if !(1..=100).contains(&view.context.len()) || !view.context.chars().all(is_plain) {
        return Err(ApiError::invalid("context", "There is no such list."));
    }
    let change = ViewChange {
        name: Some(view.name),
        columns: Some(view.columns),
        filters: view.filters,
        order_by: view.order_by,
        is_shared: Some(view.is_shared),
    };
    check(&change)?;
    let id: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO saved_views
             (team_id, context, name, columns, filters, order_by, is_shared, created_by)
         SELECT $1, $2, $3, $4, coalesce($5, '{}'), $6, $7, $8
         WHERE (SELECT count(*) FROM saved_views WHERE team_id = $1 AND context = $2
             AND (is_shared OR created_by = $8)) < $9
         RETURNING id",
    )
    .bind(team)
    .bind(view.context)
    .bind(change.name.as_deref().map(str::trim))
    .bind(change.columns.map(Stored))
    .bind(change.filters)
    .bind(change.order_by.map(Stored))
    .bind(view.is_shared)
    .bind(user)
    .bind(MOST)
    .fetch_optional(&context.postgres)
    .await
    .map_err(taken)?;
    let too_many = || ApiError::invalid("name", format!("There are already {MOST} views."));
    let id = id.ok_or_else(too_many)?;
    let view = one(&context, team, Some(user), id).await?;
    Ok((StatusCode::CREATED, Json(view)))
}

/// Of someone else's view, whoever sees it learns that it is not theirs.
async fn missing(context: &Context, team: TeamId, user: UserId, id: Uuid) -> ApiError {
    match one(context, team, Some(user), id).await {
        Ok(_) => ApiError::Forbidden,
        Err(error) => error,
    }
}

#[utoipa::path(patch, path = "/api/projects/{team_id}/saved_views/{id}",
    operation_id = "updateSavedView",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = ViewChange,
    responses((status = 200, body = View), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn update(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team_id, id)): Path<(String, String)>,
    change: Result<Json<ViewChange>, JsonRejection>,
) -> Result<Json<View>, ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, WRITE).await?;
    let user = user(&access)?;
    let id = id.parse().map_err(|_| ApiError::NotFound)?;
    let change = body(change)?;
    check(&change)?;
    let changed = sqlx::query(
        "UPDATE saved_views SET name = coalesce($4, name), columns = coalesce($5, columns),
             filters = coalesce($6, filters), order_by = coalesce($7, order_by),
             is_shared = coalesce($8, is_shared), updated_at = now()
         WHERE team_id = $1 AND created_by = $2 AND id = $3",
    )
    .bind(team)
    .bind(user)
    .bind(id)
    .bind(change.name.as_deref().map(str::trim))
    .bind(change.columns.map(Stored))
    .bind(change.filters)
    .bind(change.order_by.map(Stored))
    .bind(change.is_shared)
    .execute(&context.postgres)
    .await
    .map_err(taken)?;
    if changed.rows_affected() == 0 {
        return Err(missing(&context, team, user, id).await);
    }
    Ok(Json(one(&context, team, Some(user), id).await?))
}

#[utoipa::path(delete, path = "/api/projects/{team_id}/saved_views/{id}",
    operation_id = "deleteSavedView",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn delete(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team_id, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, WRITE).await?;
    let user = user(&access)?;
    let id = id.parse().map_err(|_| ApiError::NotFound)?;
    let deleted =
        sqlx::query("DELETE FROM saved_views WHERE team_id = $1 AND created_by = $2 AND id = $3");
    let deleted = deleted.bind(team).bind(user).bind(id);
    match deleted.execute(&context.postgres).await?.rows_affected() {
        0 => Err(missing(&context, team, user, id).await),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}
