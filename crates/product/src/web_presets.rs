//! Filters of web analytics under a name, for everybody in a project. In PostHog's format.
//! What a preset holds is what the page has in its address, so the server does not read it.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use utoipa::IntoParams;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::http::{Body, Params, QueryOf, access, add, contains, log, user_json};
use crate::insights::short_id;

const TAG: &str = "web analytics";
// The numbers are those of queries, so who can ask for them sees the presets.
const READ: Scope = Scope::read("insight");
const WRITE: Scope = Scope::write("insight");
const SCOPE: &str = "WebAnalyticsFilterPreset";
const MAX_PRESETS: i64 = 500;
const MAX_FILTERS: usize = 100_000;

macro_rules! preset_json {
    () => {
        concat!(
            "jsonb_build_object('id', p.id, 'short_id', p.short_id, 'name', p.name, ",
            "'description', p.description, 'pinned', p.pinned, 'filters', p.filters, ",
            "'deleted', false, 'created_at', p.created_at, ",
            "'last_modified_at', p.last_modified_at, 'created_by', ",
            user_json!("p.created_by"),
            ")"
        )
    };
}

pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for endpoints in [
        routes!(list_presets, create_preset),
        routes!(get_preset, update_preset, delete_preset),
    ] {
        router = add(router, endpoints);
    }
    router
}

fn name(body: &Body) -> Result<Option<String>, ApiError> {
    let name = body.text("name", 400)?.map(|name| name.trim().to_owned());
    if name.as_deref() == Some("") {
        return Err(ApiError::invalid("name", "This field may not be blank."));
    }
    Ok(name)
}

fn filters(body: &Body) -> Result<Option<Value>, ApiError> {
    let filters = body.object("filters")?;
    let is_large = |filters: &Value| filters.to_string().len() > MAX_FILTERS;
    if filters.as_ref().is_some_and(is_large) {
        return Err(ApiError::invalid("filters", "Too large."));
    }
    Ok(filters)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct PresetQuery {
    /// A part of the name or the description.
    search: Option<String>,
}

/// Pinned ones first, then those that changed last.
#[utoipa::path(get, path = "/api/projects/{team_id}/web_analytics_filter_presets/",
    operation_id = "listWebAnalyticsPresets", tag = TAG,
    params(("team_id" = i64, Path), PresetQuery),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn list_presets(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<PresetQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let search = query.search.filter(|search| !search.trim().is_empty());
    let all: Vec<Value> = sqlx::query_scalar(concat!(
        "SELECT ",
        preset_json!(),
        " FROM web_analytics_presets p WHERE p.team_id = $1
            AND ($2::text IS NULL OR p.name ILIKE $2 OR p.description ILIKE $2)
         ORDER BY p.pinned DESC, p.last_modified_at DESC, p.id DESC"
    ))
    .bind(access.owner)
    .bind(search.map(|search| contains(&search)))
    .fetch_all(&context.postgres)
    .await?;
    let list = json!({"count": all.len(), "next": null, "previous": null, "results": all});
    Ok(Json(list))
}

#[utoipa::path(post, path = "/api/projects/{team_id}/web_analytics_filter_presets/",
    operation_id = "createWebAnalyticsPreset", tag = TAG, params(("team_id" = i64, Path)),
    request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody)))]
async fn create_preset(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let required = || ApiError::invalid("name", "This field is required.");
    let name = name(&body)?.ok_or_else(required)?;
    let mut transaction = context.postgres.begin().await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM web_analytics_presets WHERE team_id = $1")
            .bind(access.owner)
            .fetch_one(&mut *transaction)
            .await?;
    if count >= MAX_PRESETS {
        return Err(ApiError::invalid(
            "name",
            "Too many saved filters. Delete some first.",
        ));
    }
    let made: Value = sqlx::query_scalar(concat!(
        "WITH p AS (INSERT INTO web_analytics_presets
            (team_id, short_id, name, description, pinned, filters, created_by)
            VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING *)
         SELECT ",
        preset_json!(),
        " FROM p"
    ))
    .bind(access.owner)
    .bind(short_id())
    .bind(&name)
    .bind(body.text("description", 1000)?.unwrap_or_default())
    .bind(body.flag("pinned")?.unwrap_or(false))
    .bind(filters(&body)?.unwrap_or(json!({})))
    .bind(access.user)
    .fetch_one(&mut *transaction)
    .await?;
    let id = made["id"].as_i64().unwrap_or_default();
    log(
        &mut transaction,
        &access,
        (SCOPE, id),
        "created",
        &name,
        &[],
    )
    .await?;
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(made)))
}

#[utoipa::path(get, path = "/api/projects/{team_id}/web_analytics_filter_presets/{short_id}/",
    operation_id = "getWebAnalyticsPreset", tag = TAG,
    params(("team_id" = i64, Path), ("short_id" = String, Path)),
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn get_preset(
    State(context): State<Context>,
    Params((team, short_id)): Params<(i64, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let found: Option<Value> = sqlx::query_scalar(concat!(
        "SELECT ",
        preset_json!(),
        " FROM web_analytics_presets p WHERE p.team_id = $1 AND p.short_id = $2"
    ))
    .bind(access.owner)
    .bind(short_id)
    .fetch_optional(&context.postgres)
    .await?;
    Ok(Json(found.ok_or(ApiError::NotFound)?))
}

#[utoipa::path(patch, path = "/api/projects/{team_id}/web_analytics_filter_presets/{short_id}/",
    operation_id = "updateWebAnalyticsPreset", tag = TAG,
    params(("team_id" = i64, Path), ("short_id" = String, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn update_preset(
    State(context): State<Context>,
    Params((team, short_id)): Params<(i64, String)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let mut transaction = context.postgres.begin().await?;
    let changed: Option<Value> = sqlx::query_scalar(concat!(
        "WITH p AS (UPDATE web_analytics_presets SET name = coalesce($3, name),
            description = coalesce($4, description), pinned = coalesce($5, pinned),
            filters = coalesce($6, filters), last_modified_at = now()
            WHERE team_id = $1 AND short_id = $2 RETURNING *)
         SELECT ",
        preset_json!(),
        " FROM p"
    ))
    .bind(access.owner)
    .bind(short_id)
    .bind(name(&body)?)
    .bind(body.text("description", 1000)?)
    .bind(body.flag("pinned")?)
    .bind(filters(&body)?)
    .fetch_optional(&mut *transaction)
    .await?;
    let changed = changed.ok_or(ApiError::NotFound)?;
    let fields = ["name", "description", "pinned", "filters"];
    let fields: Vec<_> = fields
        .into_iter()
        .filter(|field| body.0.contains_key(*field))
        .collect();
    let id = changed["id"].as_i64().unwrap_or_default();
    let name = changed["name"].as_str().unwrap_or_default();
    log(
        &mut transaction,
        &access,
        (SCOPE, id),
        "updated",
        name,
        &fields,
    )
    .await?;
    transaction.commit().await?;
    Ok(Json(changed))
}

#[utoipa::path(delete, path = "/api/projects/{team_id}/web_analytics_filter_presets/{short_id}/",
    operation_id = "deleteWebAnalyticsPreset", tag = TAG,
    params(("team_id" = i64, Path), ("short_id" = String, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
async fn delete_preset(
    State(context): State<Context>,
    Params((team, short_id)): Params<(i64, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let mut transaction = context.postgres.begin().await?;
    let gone: Option<(i64, String)> = sqlx::query_as(
        "DELETE FROM web_analytics_presets WHERE team_id = $1 AND short_id = $2 RETURNING id, name",
    )
    .bind(access.owner)
    .bind(short_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let (id, name) = gone.ok_or(ApiError::NotFound)?;
    log(
        &mut transaction,
        &access,
        (SCOPE, id),
        "deleted",
        &name,
        &[],
    )
    .await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
