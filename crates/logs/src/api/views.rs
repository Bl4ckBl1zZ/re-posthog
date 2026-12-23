//! Saved filters of both pages. The same table, but each product has its own scope.

use axum::http::StatusCode;
use serde::Serialize;
use sqlx::types::Json as Stored;
use uuid::Uuid;

use super::*;
use crate::settings::given;

const MAX_VIEWS: i64 = 500;
const MAX_FILTERS: usize = 100_000;

#[derive(Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct View {
    id: Uuid,
    short_id: String,
    name: String,
    /// What the page needs to show it again.
    #[schema(value_type = Object)]
    filters: Value,
    #[schema(value_type = Option<Vec<Object>>)]
    columns: Option<Value>,
    pinned: bool,
    created_at: DateTime<Utc>,
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct ViewPage {
    count: usize,
    next: Option<String>,
    previous: Option<String>,
    results: Vec<View>,
}

#[derive(Default, Deserialize, ToSchema)]
#[serde(default)]
pub(crate) struct ChangeView {
    name: Option<String>,
    #[schema(value_type = Option<Object>)]
    filters: Option<Value>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Vec<Object>>)]
    columns: Option<Option<Value>>,
    pinned: Option<bool>,
}

const COLUMNS: &str = "view.id, view.short_id, view.name, view.filters, view.columns, \
    view.pinned, view.created_at, view.updated_at, CASE WHEN users.id IS NOT NULL THEN \
    jsonb_build_object('id', users.id, 'first_name', users.name, 'email', users.email) \
    END AS created_by";

impl ChangeView {
    fn check(&self) -> Result<(), ApiError> {
        if let Some(name) = &self.name {
            if name.trim().is_empty() || name.contains('\0') {
                return Err(ApiError::invalid("name", "Give it a name."));
            }
            if name.chars().count() > 400 {
                return Err(ApiError::invalid("name", "Use at most 400 characters."));
            }
        }
        let wrong = |attr, detail: &str| Err(ApiError::invalid(attr, detail));
        // Postgres cannot store NUL.
        let bad = |value: &Value| {
            let text = value.to_string();
            text.len() > MAX_FILTERS || text.contains("\\u0000")
        };
        if self
            .filters
            .as_ref()
            .is_some_and(|filters| !filters.is_object() || bad(filters))
        {
            return wrong("filters", "This must be an object, and not too large.");
        }
        let columns = self.columns.as_ref().and_then(Option::as_ref);
        if columns.is_some_and(|columns| !columns.is_array() || bad(columns)) {
            return wrong("columns", "This must be a list, and not too long.");
        }
        Ok(())
    }
}

async fn list(context: &Context, team: &Team, product: &str) -> Result<Json<ViewPage>, ApiError> {
    let sql = format!(
        "SELECT {COLUMNS} FROM logs_views view LEFT JOIN users ON users.id = view.created_by \
         WHERE view.team_id = $1 AND view.product = $2 \
         ORDER BY view.pinned DESC, view.created_at DESC LIMIT $3"
    );
    let rows = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(team.id)
        .bind(product);
    let results: Vec<View> = rows.bind(MAX_VIEWS).fetch_all(&context.postgres).await?;
    Ok(Json(ViewPage {
        count: results.len(),
        next: None,
        previous: None,
        results,
    }))
}

async fn read(context: &Context, team: &Team, product: &str, id: &str) -> Result<View, ApiError> {
    let sql = format!(
        "SELECT {COLUMNS} FROM logs_views view LEFT JOIN users ON users.id = view.created_by \
         WHERE view.team_id = $1 AND view.product = $2 AND view.short_id = $3"
    );
    let row = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(team.id)
        .bind(product);
    Ok(row.bind(id).fetch_one(&context.postgres).await?)
}

async fn create(
    context: &Context,
    access: &TeamAccess,
    product: &str,
    view: ChangeView,
) -> Result<(StatusCode, Json<View>), ApiError> {
    view.check()?;
    let name = view
        .name
        .ok_or_else(|| ApiError::invalid("name", "Give it a name."))?;
    let team = &access.team;
    let short_id: String = Uuid::new_v4()
        .simple()
        .to_string()
        .chars()
        .take(12)
        .collect();
    let added = sqlx::query(
        "INSERT INTO logs_views (team_id, product, short_id, name, filters, columns, pinned, \
         created_by) SELECT $1, $2, $3, $4, $5, $6, $7, $8 \
         WHERE (SELECT count(*) FROM logs_views WHERE team_id = $1 AND product = $2) < $9",
    )
    .bind(team.id)
    .bind(product)
    .bind(&short_id)
    .bind(name)
    .bind(Stored(view.filters.unwrap_or_else(|| json!({}))))
    .bind(view.columns.flatten().map(Stored))
    .bind(view.pinned.unwrap_or(false))
    .bind(access.user_id)
    .bind(MAX_VIEWS)
    .execute(&context.postgres)
    .await?;
    if added.rows_affected() == 0 {
        let detail = format!("There are already {MAX_VIEWS} saved views.");
        return Err(ApiError::invalid("name", detail));
    }
    let view = self::read(context, team, product, &short_id).await?;
    Ok((StatusCode::CREATED, Json(view)))
}

async fn change(
    context: &Context,
    team: &Team,
    product: &str,
    id: &str,
    change: ChangeView,
) -> Result<Json<View>, ApiError> {
    change.check()?;
    let has_columns = change.columns.is_some();
    sqlx::query(
        "UPDATE logs_views SET name = coalesce($4, name), filters = coalesce($5, filters), \
         columns = CASE WHEN $6 THEN $7 ELSE columns END, pinned = coalesce($8, pinned), \
         updated_at = now() WHERE team_id = $1 AND product = $2 AND short_id = $3",
    )
    .bind(team.id)
    .bind(product)
    .bind(id)
    .bind(change.name)
    .bind(change.filters.map(Stored))
    .bind(has_columns)
    .bind(change.columns.flatten().map(Stored))
    .bind(change.pinned)
    .execute(&context.postgres)
    .await?;
    Ok(Json(self::read(context, team, product, id).await?))
}

async fn delete(
    context: &Context,
    team: &Team,
    product: &str,
    id: &str,
) -> Result<StatusCode, ApiError> {
    let deleted =
        sqlx::query("DELETE FROM logs_views WHERE team_id = $1 AND product = $2 AND short_id = $3");
    let deleted = deleted.bind(team.id).bind(product).bind(id);
    match deleted.execute(&context.postgres).await?.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

#[utoipa::path(get, path = "/api/projects/{team_id}/logs/views", operation_id = "listLogsViews",
    params(("team_id" = i64, Path)),
    responses((status = 200, body = ViewPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn list_logs(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
) -> Result<Json<ViewPage>, ApiError> {
    let access = access(&context, &headers, &team, LOGS).await?;
    list(&context, &access.team, "logs").await
}

#[utoipa::path(post, path = "/api/projects/{team_id}/logs/views", operation_id = "createLogsView",
    params(("team_id" = i64, Path)),
    request_body = ChangeView,
    responses((status = 201, body = View), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn create_logs(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<ChangeView>,
) -> Result<(StatusCode, Json<View>), ApiError> {
    let access = access(&context, &headers, &team, Scope::write("logs")).await?;
    create(&context, &access, "logs", body(sent)?).await
}

#[utoipa::path(get, path = "/api/projects/{team_id}/logs/views/{short_id}", operation_id = "getLogsView",
    params(("team_id" = i64, Path), ("short_id" = String, Path)),
    responses((status = 200, body = View), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn read_logs(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team, id)): Path<(String, String)>,
) -> Result<Json<View>, ApiError> {
    let access = access(&context, &headers, &team, LOGS).await?;
    read(&context, &access.team, "logs", &id).await.map(Json)
}

#[utoipa::path(patch, path = "/api/projects/{team_id}/logs/views/{short_id}", operation_id = "changeLogsView",
    params(("team_id" = i64, Path), ("short_id" = String, Path)),
    request_body = ChangeView,
    responses((status = 200, body = View), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn change_logs(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team, id)): Path<(String, String)>,
    sent: Body<ChangeView>,
) -> Result<Json<View>, ApiError> {
    let access = access(&context, &headers, &team, Scope::write("logs")).await?;
    change(&context, &access.team, "logs", &id, body(sent)?).await
}

#[utoipa::path(delete, path = "/api/projects/{team_id}/logs/views/{short_id}", operation_id = "deleteLogsView",
    params(("team_id" = i64, Path), ("short_id" = String, Path)),
    responses((status = 204), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn delete_logs(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, &team, Scope::write("logs")).await?;
    delete(&context, &access.team, "logs", &id).await
}

#[utoipa::path(get, path = "/api/projects/{team_id}/tracing/views", operation_id = "listTracingViews",
    params(("team_id" = i64, Path)),
    responses((status = 200, body = ViewPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn list_tracing(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
) -> Result<Json<ViewPage>, ApiError> {
    let access = access(&context, &headers, &team, TRACING).await?;
    list(&context, &access.team, "tracing").await
}

#[utoipa::path(post, path = "/api/projects/{team_id}/tracing/views", operation_id = "createTracingView",
    params(("team_id" = i64, Path)),
    request_body = ChangeView,
    responses((status = 201, body = View), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn create_tracing(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<ChangeView>,
) -> Result<(StatusCode, Json<View>), ApiError> {
    let access = access(&context, &headers, &team, Scope::write("tracing")).await?;
    create(&context, &access, "tracing", body(sent)?).await
}

#[utoipa::path(get, path = "/api/projects/{team_id}/tracing/views/{short_id}", operation_id = "getTracingView",
    params(("team_id" = i64, Path), ("short_id" = String, Path)),
    responses((status = 200, body = View), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn read_tracing(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team, id)): Path<(String, String)>,
) -> Result<Json<View>, ApiError> {
    let access = access(&context, &headers, &team, TRACING).await?;
    read(&context, &access.team, "tracing", &id).await.map(Json)
}

#[utoipa::path(patch, path = "/api/projects/{team_id}/tracing/views/{short_id}", operation_id = "changeTracingView",
    params(("team_id" = i64, Path), ("short_id" = String, Path)),
    request_body = ChangeView,
    responses((status = 200, body = View), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn change_tracing(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team, id)): Path<(String, String)>,
    sent: Body<ChangeView>,
) -> Result<Json<View>, ApiError> {
    let access = access(&context, &headers, &team, Scope::write("tracing")).await?;
    change(&context, &access.team, "tracing", &id, body(sent)?).await
}

#[utoipa::path(delete, path = "/api/projects/{team_id}/tracing/views/{short_id}", operation_id = "deleteTracingView",
    params(("team_id" = i64, Path), ("short_id" = String, Path)),
    responses((status = 204), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn delete_tracing(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, &team, Scope::write("tracing")).await?;
    delete(&context, &access.team, "tracing", &id).await
}
