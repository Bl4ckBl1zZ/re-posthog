//! Variables that SQL insights can use: `{variables.country}`.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use crate::http::{Body, Params, access, add};

const TAG: &str = "insight_variables";
const READ: Scope = Scope::read("insight_variable");
const WRITE: Scope = Scope::write("insight_variable");
const READ_INSIGHTS: Scope = Scope::read("insight");
const TYPES: [&str; 5] = ["String", "Number", "Boolean", "List", "Date"];

pub fn routes() -> OpenApiRouter<Context> {
    let router = add(OpenApiRouter::new(), routes!(list, create));
    let router = add(router, routes!(update, delete));
    add(router, routes!(insights))
}

/// In PostHog's form, where `options` is `values`.
macro_rules! variable_json {
    () => {
        "jsonb_build_object('id', id, 'name', name, 'code_name', code_name, 'type', type, \
         'default_value', default_value, 'values', options, 'is_multi', is_multi, \
         'values_query', values_query)"
    };
}

/// All variables of the project.
#[utoipa::path(get, path = "/api/projects/{team_id}/insight_variables/",
    operation_id = "listInsightVariables", tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let all: Vec<Value> = sqlx::query_scalar(concat!(
        "SELECT ",
        variable_json!(),
        " FROM query_variables WHERE project_id = $1 ORDER BY lower(name), id"
    ))
    .bind(access.team.project_id)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(
        json!({"count": all.len(), "next": null, "previous": null, "results": all}),
    ))
}

/// The insights whose query uses this variable, by name.
#[utoipa::path(get, path = "/api/projects/{team_id}/insight_variables/{id}/insights/",
    operation_id = "listInsightsOfVariable", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn insights(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    // Their names are more than a key for variables alone may see.
    context
        .auth
        .team(&headers, access.team.id, READ_INSIGHTS)
        .await?;
    let known: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM query_variables WHERE id = $1 AND project_id = $2")
            .bind(id)
            .bind(access.team.project_id)
            .fetch_optional(&context.postgres)
            .await?;
    known.ok_or(ApiError::NotFound)?;
    // `variables` has their ids as keys.
    let all: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('id', i.id, 'short_id', i.short_id, 'name', i.name,
            'created_at', i.created_at, 'last_modified_at', i.last_modified_at, 'last_viewed_at',
            (SELECT max(v.viewed_at) FROM insight_views v WHERE v.insight_id = i.id))
         FROM insights i WHERE i.team_id = $1 AND i.deleted_at IS NULL
            AND (i.query #> '{source,variables}' ? $2 OR i.query -> 'variables' ? $2)
         ORDER BY lower(i.name), i.id LIMIT 500",
    )
    .bind(access.owner)
    .bind(id.to_string())
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(json!({
        "count": all.len(), "next": null, "previous": null, "results": all,
    })))
}

/// What is in the body.
struct Fields {
    name: Option<String>,
    kind: Option<String>,
    options: Option<Value>,
    is_multi: Option<bool>,
    /// Empty: the choices are in `options`.
    values_query: Option<String>,
}

fn check(body: &Body) -> Result<Fields, ApiError> {
    let name = body.text("name", 400)?.map(|name| name.trim().to_owned());
    if name.as_deref() == Some("") {
        return Err(ApiError::invalid("name", "This field may not be blank."));
    }
    let kind = body.text("type", 20)?;
    if kind.as_deref().is_some_and(|kind| !TYPES.contains(&kind)) {
        return Err(ApiError::invalid("type", "Not a type of variable."));
    }
    let options = match body.0.get("values") {
        None => None,
        Some(Value::Null) => Some(json!([])),
        Some(list @ Value::Array(_)) => Some(list.clone()),
        Some(_) => return Err(ApiError::invalid("values", "A list is needed.")),
    };
    Ok(Fields {
        name,
        kind,
        options,
        is_multi: body.flag("is_multi")?,
        values_query: body.text("values_query", 100_000)?,
    })
}

/// `My country` is `my_country` in SQL.
fn code_name(name: &str) -> String {
    let characters = name.to_lowercase();
    let characters = characters.trim().chars();
    let clean = characters.map(|c| if c.is_whitespace() { '_' } else { c });
    clean
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

#[utoipa::path(post, path = "/api/projects/{team_id}/insight_variables/",
    operation_id = "createInsightVariable", tag = TAG, params(("team_id" = i64, Path)),
    request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody)))]
async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let fields = check(&body)?;
    let name = fields.name;
    let name = name.ok_or_else(|| ApiError::invalid("name", "This field is required."))?;
    let kind = fields.kind;
    let kind = kind.ok_or_else(|| ApiError::invalid("type", "This field is required."))?;
    let code = code_name(&name);
    if code.is_empty() {
        return Err(ApiError::invalid("name", "Use letters or numbers."));
    }
    let made: Option<Value> = sqlx::query_scalar(concat!(
        "INSERT INTO query_variables (project_id, name, code_name, type, default_value, options,
             is_multi, values_query)
         VALUES ($1, $2, $3, $4, $5, $6, coalesce($7, false), nullif(trim($8), '')) ON CONFLICT (project_id, code_name) DO NOTHING
         RETURNING ",
        variable_json!()
    ))
    .bind(access.team.project_id)
    .bind(name)
    .bind(code)
    .bind(kind)
    .bind(body.0.get("default_value"))
    .bind(fields.options.unwrap_or(json!([])))
    .bind(fields.is_multi)
    .bind(fields.values_query)
    .fetch_optional(&context.postgres)
    .await?;
    let made =
        made.ok_or_else(|| ApiError::invalid("name", "A variable with this name exists."))?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// Changes a variable. Its name in SQL stays, so that queries go on working.
#[utoipa::path(patch, path = "/api/projects/{team_id}/insight_variables/{id}/",
    operation_id = "updateInsightVariable", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let fields = check(&body)?;
    let changed: Option<Value> = sqlx::query_scalar(concat!(
        "UPDATE query_variables SET name = coalesce($3, name), type = coalesce($4, type),
            options = coalesce($5, options),
            default_value = CASE WHEN $6 THEN $7 ELSE default_value END,
            is_multi = coalesce($8, is_multi),
            values_query = CASE WHEN $9::text IS NULL THEN values_query
                ELSE nullif(trim($9), '') END
         WHERE project_id = $1 AND id = $2 RETURNING ",
        variable_json!()
    ))
    .bind(access.team.project_id)
    .bind(id)
    .bind(fields.name)
    .bind(fields.kind)
    .bind(fields.options)
    .bind(body.0.contains_key("default_value"))
    .bind(body.0.get("default_value"))
    .bind(fields.is_multi)
    .bind(fields.values_query)
    .fetch_optional(&context.postgres)
    .await?;
    changed.map(Json).ok_or(ApiError::NotFound)
}

#[utoipa::path(delete, path = "/api/projects/{team_id}/insight_variables/{id}/",
    operation_id = "deleteInsightVariable", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let done = sqlx::query("DELETE FROM query_variables WHERE project_id = $1 AND id = $2")
        .bind(access.team.project_id)
        .bind(id)
        .execute(&context.postgres)
        .await?;
    match done.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}
