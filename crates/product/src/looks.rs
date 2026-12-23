//! Colours of charts, and what a dashboard has of its own on top of its filters: fixed colours
//! of values, a theme and quick filters. All in PostHog's format.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::ProjectId;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use utoipa::IntoParams;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use crate::http::{Access, Body, Params, QueryOf, access, add};

const TAG: &str = "dashboards";
const READ: Scope = Scope::read("dashboard");
const WRITE: Scope = Scope::write("dashboard");
const MAX_COLORS: usize = 1000;
const MAX_THEME: usize = 50;
const MAX_FILTERS: usize = 50;
const MAX_OPTIONS: usize = 200;

pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for endpoints in [
        routes!(list_themes, create_theme),
        routes!(update_theme, delete_theme),
        routes!(list_filters, create_filter),
        routes!(update_filter, delete_filter),
    ] {
        router = add(router, endpoints);
    }
    router
}

fn list(all: Vec<Value>) -> Json<Value> {
    Json(json!({"count": all.len(), "next": null, "previous": null, "results": all}))
}

fn required(key: &str) -> impl Fn() -> ApiError {
    let key = key.to_owned();
    move || ApiError::invalid(&key, "This field is required.")
}

fn name(body: &Body, key: &str, max: usize) -> Result<Option<String>, ApiError> {
    let name = body.text(key, max)?.map(|name| name.trim().to_owned());
    if name.as_deref() == Some("") {
        return Err(ApiError::invalid(key, "This field may not be blank."));
    }
    Ok(name)
}

// --- Fields of a dashboard ----------------------------------------------------------------

/// `preset-3` is the third colour of the theme.
fn is_token(value: &Value) -> bool {
    let number = value.as_str().and_then(|text| text.strip_prefix("preset-"));
    let number = number.filter(|number| !number.starts_with('0') && !number.starts_with('+'));
    number.is_some_and(|number| number.parse::<u16>().is_ok())
}

fn breakdown_colors(value: &Value) -> Result<Value, ApiError> {
    let invalid = |detail: &str| ApiError::invalid("breakdown_colors", detail);
    let entries = match value {
        Value::Null => return Ok(json!([])),
        Value::Array(entries) if entries.len() <= MAX_COLORS => entries,
        _ => return Err(invalid("A list of colours is needed.")),
    };
    for entry in entries {
        let is_text = |key: &str| entry[key].is_null() || entry[key].is_string();
        if entry["breakdownValue"].is_null() || !is_text("breakdownType") {
            return Err(invalid("Each colour needs a `breakdownValue`."));
        }
        if !entry["colorToken"].is_null() && !is_token(&entry["colorToken"]) {
            return Err(invalid("`colorToken` is `preset-1` or a higher number."));
        }
    }
    let entries = json!(entries);
    if entries.to_string().len() > 200_000 {
        return Err(invalid("Too large."));
    }
    Ok(entries)
}

/// Writes these fields of a dashboard, as far as they are in the body.
pub async fn change(
    connection: &mut PgConnection,
    access: &Access,
    dashboard: i64,
    body: &Body,
) -> Result<(), ApiError> {
    let given = |key: &str| body.0.get(key);
    if let Some(colors) = given("breakdown_colors") {
        sqlx::query("UPDATE dashboards SET breakdown_colors = $2 WHERE id = $1")
            .bind(dashboard)
            .bind(breakdown_colors(colors)?)
            .execute(&mut *connection)
            .await?;
    }
    if let Some(theme) = given("data_color_theme_id") {
        let invalid = || ApiError::invalid("data_color_theme_id", "This theme does not exist.");
        if !theme.is_null() && theme.as_i64().is_none() {
            return Err(invalid());
        }
        let changed = sqlx::query(
            "UPDATE dashboards SET data_color_theme_id = $2 WHERE id = $1
                AND ($2::bigint IS NULL OR EXISTS (SELECT FROM data_color_themes
                    WHERE id = $2 AND (project_id IS NULL OR project_id = $3)))",
        );
        let changed = changed
            .bind(dashboard)
            .bind(theme.as_i64())
            .bind(access.team.project_id)
            .execute(&mut *connection)
            .await?;
        if changed.rows_affected() == 0 {
            return Err(invalid());
        }
    }
    if let Some(filters) = given("quick_filter_ids") {
        let empty = Vec::new();
        let ids = match filters {
            Value::Null => &empty,
            Value::Array(ids) if ids.len() <= MAX_FILTERS => ids,
            _ => {
                return Err(ApiError::invalid(
                    "quick_filter_ids",
                    "A list of ids is needed.",
                ));
            }
        };
        let ids: Vec<Uuid> = ids
            .iter()
            .filter_map(|id| id.as_str()?.parse().ok())
            .collect();
        // Those that somebody has deleted in the meantime are left out, as in PostHog.
        sqlx::query(
            "UPDATE dashboards SET quick_filter_ids = coalesce((SELECT jsonb_agg(f.id ORDER BY place)
                FROM unnest($2::uuid[]) WITH ORDINALITY AS wanted (id, place)
                JOIN quick_filters f ON f.id = wanted.id AND f.team_id = $3), '[]')
             WHERE id = $1",
        )
        .bind(dashboard)
        .bind(ids)
        .bind(access.owner)
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

/// The badge of a tile, if it is given.
pub fn badge(tile: &Value) -> Result<Option<Option<&str>>, ApiError> {
    match tile.get("badge") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(badge)) if ["winner", "cheeky-hog"].contains(&badge.as_str()) => {
            Ok(Some(Some(badge)))
        }
        Some(_) => Err(ApiError::invalid("tiles", "Not a badge.")),
    }
}

// --- Themes ---------------------------------------------------------------------------------

macro_rules! theme_json {
    () => {
        "jsonb_build_object('id', id, 'name', name, 'colors', colors, \
         'is_global', project_id IS NULL, 'created_at', created_at)"
    };
}

/// The themes that a project can use.
pub async fn themes(postgres: &PgPool, project: ProjectId) -> Result<Vec<Value>, ApiError> {
    let all = sqlx::query_scalar(concat!(
        "SELECT ",
        theme_json!(),
        " FROM data_color_themes WHERE project_id = $1 OR project_id IS NULL ORDER BY id"
    ));
    Ok(all.bind(project).fetch_all(postgres).await?)
}

/// Own colours for charts. The usual ones are not in the list. `default_data_theme` is the id
/// of the one that all charts of the project have, if somebody has chosen one.
#[utoipa::path(get, path = "/api/projects/{team_id}/data_color_themes/",
    operation_id = "listDataColorThemes", tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn list_themes(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let all = themes(&context.postgres, access.team.project_id).await?;
    let Json(mut answer) = list(all);
    answer["default_data_theme"] = access.team.settings["default_data_theme"].clone();
    Ok(Json(answer))
}

/// `#1d4aff` or `#fff`. PostHog's editor writes nothing else.
fn is_color(value: &Value) -> bool {
    let digits = value.as_str().and_then(|text| text.strip_prefix('#'));
    digits.is_some_and(|digits| {
        [3, 6].contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_hexdigit())
    })
}

fn colors(body: &Body) -> Result<Option<Value>, ApiError> {
    let Some(colors) = body.0.get("colors") else {
        return Ok(None);
    };
    let is_right = colors.as_array().is_some_and(|colors| {
        (1..=MAX_THEME).contains(&colors.len()) && colors.iter().all(is_color)
    });
    if !is_right {
        let detail = "A list of colours such as #1d4aff is needed.";
        return Err(ApiError::invalid("colors", detail));
    }
    Ok(Some(colors.clone()))
}

#[utoipa::path(post, path = "/api/projects/{team_id}/data_color_themes/",
    operation_id = "createDataColorTheme", tag = TAG, params(("team_id" = i64, Path)),
    request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody)))]
async fn create_theme(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let title = name(&body, "name", 100)?.ok_or_else(required("name"))?;
    let colors = colors(&body)?.ok_or_else(required("colors"))?;
    let made: Value = sqlx::query_scalar(concat!(
        "INSERT INTO data_color_themes (project_id, name, colors, created_by)
         VALUES ($1, $2, $3, $4) RETURNING ",
        theme_json!()
    ))
    .bind(access.team.project_id)
    .bind(title)
    .bind(colors)
    .bind(access.user)
    .fetch_one(&context.postgres)
    .await?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// Changes a theme of this project. Those for all projects stay as they are.
#[utoipa::path(patch, path = "/api/projects/{team_id}/data_color_themes/{id}/",
    operation_id = "updateDataColorTheme", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn update_theme(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let changed: Option<Value> = sqlx::query_scalar(concat!(
        "UPDATE data_color_themes SET name = coalesce($3, name), colors = coalesce($4, colors)
         WHERE project_id = $1 AND id = $2 RETURNING ",
        theme_json!()
    ))
    .bind(access.team.project_id)
    .bind(id)
    .bind(name(&body, "name", 100)?)
    .bind(colors(&body)?)
    .fetch_optional(&context.postgres)
    .await?;
    Ok(Json(changed.ok_or(ApiError::NotFound)?))
}

/// What used it gets the usual colours.
#[utoipa::path(delete, path = "/api/projects/{team_id}/data_color_themes/{id}/",
    operation_id = "deleteDataColorTheme", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
async fn delete_theme(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let gone = sqlx::query("DELETE FROM data_color_themes WHERE project_id = $1 AND id = $2")
        .bind(access.team.project_id)
        .bind(id)
        .execute(&context.postgres)
        .await?;
    match gone.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

// --- Quick filters ----------------------------------------------------------------------------

macro_rules! filter_json {
    () => {
        "jsonb_build_object('id', id, 'name', name, 'property_name', property_name, \
         'type', type, 'options', options, 'contexts', contexts, 'created_at', created_at, \
         'updated_at', updated_at)"
    };
}

const CONTEXTS: [&str; 3] = ["dashboards", "error-tracking-issue-filters", "logs-filters"];

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct FilterQuery {
    /// Only those that are offered there, such as `dashboards`.
    context: Option<String>,
}

/// Filters with ready choices, the newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/quick_filters/",
    operation_id = "listQuickFilters", tag = TAG,
    params(("team_id" = i64, Path), FilterQuery),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn list_filters(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<FilterQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let all: Vec<Value> = sqlx::query_scalar(concat!(
        "SELECT ",
        filter_json!(),
        " FROM quick_filters WHERE team_id = $1 AND ($2::text IS NULL OR contexts ? $2)
         ORDER BY created_at DESC, id DESC"
    ))
    .bind(access.owner)
    .bind(query.context.filter(|context| !context.is_empty()))
    .fetch_all(&context.postgres)
    .await?;
    Ok(list(all))
}

struct Filter {
    name: Option<String>,
    property: Option<String>,
    kind: Option<String>,
    options: Option<Value>,
    contexts: Option<Value>,
}

fn read_filter(body: &Body) -> Result<Filter, ApiError> {
    let kind = body.text("type", 50)?;
    if kind
        .as_deref()
        .is_some_and(|kind| !["manual-options", "auto-discovery"].contains(&kind))
    {
        return Err(ApiError::invalid("type", "Not a kind of quick filter."));
    }
    let options = body.0.get("options").filter(|options| !options.is_null());
    if let Some(options) = options {
        let is_value = |value: &Value| match value {
            Value::Null | Value::String(_) => true,
            Value::Array(all) => all.iter().all(Value::is_string),
            _ => false,
        };
        let is_option = |option: &Value| {
            let texts = ["id", "label", "operator"];
            texts.iter().all(|key| option[*key].is_string())
                && option.get("value").is_some_and(is_value)
        };
        let is_right = options
            .as_array()
            .is_some_and(|all| all.len() <= MAX_OPTIONS && all.iter().all(is_option));
        if !is_right || options.to_string().len() > 200_000 {
            let detail = "Each option needs an `id`, a `label`, an `operator` and a `value`.";
            return Err(ApiError::invalid("options", detail));
        }
    }
    let contexts = body.0.get("contexts");
    if let Some(contexts) = contexts {
        let is_context = |one: &Value| one.as_str().is_some_and(|one| CONTEXTS.contains(&one));
        let is_right = contexts
            .as_array()
            .is_some_and(|all| !all.is_empty() && all.iter().all(is_context));
        if !is_right {
            return Err(ApiError::invalid("contexts", "Not a list of contexts."));
        }
    }
    Ok(Filter {
        name: name(body, "name", 200)?,
        property: name(body, "property_name", 500)?,
        kind,
        options: options.cloned(),
        contexts: contexts.cloned(),
    })
}

const NO_OPTIONS: &str = "Options must contain at least one item";

#[utoipa::path(post, path = "/api/projects/{team_id}/quick_filters/",
    operation_id = "createQuickFilter", tag = TAG, params(("team_id" = i64, Path)),
    request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody)))]
async fn create_filter(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let new = read_filter(&body)?;
    let kind = new.kind.unwrap_or_else(|| "manual-options".to_owned());
    let options = match kind.as_str() {
        "auto-discovery" => json!([]),
        _ => new.options.unwrap_or(json!([])),
    };
    if kind == "manual-options" && options == json!([]) {
        return Err(ApiError::invalid("options", NO_OPTIONS));
    }
    let made: Value = sqlx::query_scalar(concat!(
        "INSERT INTO quick_filters (team_id, name, property_name, type, options, contexts)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING ",
        filter_json!()
    ))
    .bind(access.owner)
    .bind(new.name.ok_or_else(required("name"))?)
    .bind(new.property.ok_or_else(required("property_name"))?)
    .bind(kind)
    .bind(options)
    .bind(new.contexts.ok_or_else(required("contexts"))?)
    .fetch_one(&context.postgres)
    .await?;
    Ok((StatusCode::CREATED, Json(made)))
}

#[utoipa::path(patch, path = "/api/projects/{team_id}/quick_filters/{id}/",
    operation_id = "updateQuickFilter", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn update_filter(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let new = read_filter(&body)?;
    let mut transaction = context.postgres.begin().await?;
    let changed: Option<Value> = sqlx::query_scalar(concat!(
        "UPDATE quick_filters SET name = coalesce($3, name),
            property_name = coalesce($4, property_name), type = coalesce($5, type),
            options = CASE WHEN coalesce($5, type) = 'auto-discovery' THEN '[]'
                ELSE coalesce($6, options) END,
            contexts = coalesce($7, contexts), updated_at = now()
         WHERE team_id = $1 AND id = $2 RETURNING ",
        filter_json!()
    ))
    .bind(access.owner)
    .bind(id)
    .bind(new.name)
    .bind(new.property)
    .bind(new.kind)
    .bind(new.options)
    .bind(new.contexts)
    .fetch_optional(&mut *transaction)
    .await?;
    let changed = changed.ok_or(ApiError::NotFound)?;
    if changed["type"] == "manual-options" && changed["options"] == json!([]) {
        return Err(ApiError::invalid("options", NO_OPTIONS));
    }
    transaction.commit().await?;
    Ok(Json(changed))
}

/// Dashboards lose it too.
#[utoipa::path(delete, path = "/api/projects/{team_id}/quick_filters/{id}/",
    operation_id = "deleteQuickFilter", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
async fn delete_filter(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let mut transaction = context.postgres.begin().await?;
    let gone = sqlx::query("DELETE FROM quick_filters WHERE team_id = $1 AND id = $2")
        .bind(access.owner)
        .bind(id)
        .execute(&mut *transaction)
        .await?;
    if gone.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    sqlx::query(
        "UPDATE dashboards SET quick_filter_ids = quick_filter_ids - $2::text
         WHERE team_id = $1 AND quick_filter_ids ? $2::text",
    )
    .bind(access.owner)
    .bind(id.to_string())
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
