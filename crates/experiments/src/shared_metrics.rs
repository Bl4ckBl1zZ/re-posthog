//! Metrics that several experiments use. PostHog's API calls them saved metrics.

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_flags::api::{Input, Page, PageQuery, Params, QueryOf};
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};

use crate::http::{access, log};
use crate::metric::Metric;
use crate::record::user_json;

const TAG: &str = "experiment_saved_metrics";

const COLUMNS: &str = concat!(
    "id, name, description, query, tags, created_at, updated_at, ",
    "(SELECT coalesce(jsonb_agg(jsonb_build_object('id', e.id, 'name', e.name, 'is_running', ",
    "e.start_date IS NOT NULL AND e.end_date IS NULL) ORDER BY e.id), '[]') ",
    "FROM experiment_saved_metric_links l JOIN experiments e ON e.id = l.experiment_id ",
    "WHERE l.saved_metric_id = experiment_saved_metrics.id AND e.deleted_at IS NULL) ",
    "AS linked_experiments, ",
    user_json!("experiment_saved_metrics.created_by")
);

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct SavedMetric {
    id: i64,
    name: String,
    description: Option<String>,
    /// An `ExperimentMetric`.
    #[schema(value_type = Object)]
    query: Value,
    tags: Vec<String>,
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    /// Experiments with this metric: `id`, `name` and `is_running`.
    #[schema(value_type = Vec<Object>)]
    linked_experiments: Value,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct SavedMetricChange {
    name: Option<String>,
    description: Option<String>,
    #[schema(value_type = Option<Object>)]
    query: Option<Value>,
    tags: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    /// In the name or the description.
    search: Option<String>,
}

async fn find(db: &mut PgConnection, team: TeamId, id: i64) -> Result<SavedMetric, ApiError> {
    let sql =
        format!("SELECT {COLUMNS} FROM experiment_saved_metrics WHERE team_id = $1 AND id = $2");
    let found = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(team).bind(id);
    found.fetch_optional(db).await?.ok_or(ApiError::NotFound)
}

/// Gives the metric an id, by which experiments sort their metrics.
fn check(change: &mut SavedMetricChange) -> Result<(), ApiError> {
    if change
        .name
        .as_ref()
        .is_some_and(|name| name.trim().is_empty())
    {
        return Err(ApiError::invalid("name", "This field may not be blank."));
    }
    for (text, attr) in [(&change.name, "name"), (&change.description, "description")] {
        if text.as_ref().is_some_and(|text| text.chars().count() > 400) {
            let detail = "Ensure this field has no more than 400 characters.";
            return Err(ApiError::invalid(attr, detail));
        }
    }
    if let Some(query) = &mut change.query {
        Metric::parse(query)
            .map_err(|error| ApiError::invalid("query", format!("Invalid metric: {error}")))?;
        if query["uuid"].as_str().unwrap_or("").is_empty() {
            query["uuid"] = uuid::Uuid::new_v4().to_string().into();
        }
    }
    if let Some(tags) = &mut change.tags {
        tags.iter_mut()
            .for_each(|tag| *tag = tag.trim().to_lowercase());
        tags.retain(|tag| !tag.is_empty());
        tags.sort();
        tags.dedup();
        if tags.len() > 100 || tags.iter().any(|tag| tag.chars().count() > 255) {
            let detail = "At most 100 tags with at most 255 characters each.";
            return Err(ApiError::invalid("tags", detail));
        }
    }
    Ok(())
}

fn taken(error: sqlx::Error) -> ApiError {
    let constraint = error
        .as_database_error()
        .and_then(|error| error.constraint());
    match constraint {
        Some("experiment_saved_metrics_name") => {
            ApiError::invalid("name", "A shared metric with this name already exists.")
        }
        _ => error.into(),
    }
}

/// Lists the shared metrics of a project.
#[utoipa::path(get, path = "/api/projects/{team_id}/experiment_saved_metrics",
    operation_id = "listExperimentSavedMetrics", tag = TAG,
    params(("team_id" = i64, Path), ListQuery),
    responses((status = 200, body = Page<SavedMetric>)))]
pub async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ListQuery>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<SavedMetric>>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let page = PageQuery::new(query.limit, query.offset)?;
    let search = query.search.filter(|text| !text.trim().is_empty());
    const CHOSEN: &str = "team_id = $1 AND ($2::text IS NULL \
        OR strpos(lower(name || ' ' || coalesce(description, '')), lower($2)) > 0)";
    let sql = format!(
        "SELECT {COLUMNS} FROM experiment_saved_metrics WHERE {CHOSEN} \
         ORDER BY created_at DESC, id DESC LIMIT $3 OFFSET $4"
    );
    let rows = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(access.team.id)
        .bind(&search)
        .bind(page.limit)
        .bind(page.offset)
        .fetch_all(&context.postgres);
    let count = format!("SELECT count(*) FROM experiment_saved_metrics WHERE {CHOSEN}");
    let count = sqlx::query_scalar(sqlx::AssertSqlSafe(count))
        .bind(access.team.id)
        .bind(&search)
        .fetch_one(&context.postgres);
    let (rows, count) = tokio::try_join!(rows, count)?;
    Ok(Json(page.answer(&context, &uri, count, rows)))
}

/// Returns a shared metric.
#[utoipa::path(get, path = "/api/projects/{team_id}/experiment_saved_metrics/{id}",
    operation_id = "getExperimentSavedMetric", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = SavedMetric)))]
pub async fn get(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<SavedMetric>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let mut db = context.postgres.acquire().await?;
    Ok(Json(find(&mut db, access.team.id, id).await?))
}

/// Creates a shared metric.
#[utoipa::path(post, path = "/api/projects/{team_id}/experiment_saved_metrics",
    operation_id = "createExperimentSavedMetric", tag = TAG, params(("team_id" = i64, Path)),
    request_body = SavedMetricChange, responses((status = 201, body = SavedMetric)))]
pub async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(mut change): Input<SavedMetricChange>,
) -> Result<(StatusCode, Json<SavedMetric>), ApiError> {
    let access = access(&context, &headers, team, true).await?;
    change.name.get_or_insert_default();
    if change.query.is_none() {
        return Err(ApiError::invalid(
            "query",
            "Query is required to create a saved metric",
        ));
    }
    check(&mut change)?;
    let mut db = context.postgres.begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO experiment_saved_metrics \
         (team_id, name, description, query, tags, created_by) \
         VALUES ($1, $2, $3, $4, coalesce($5, '{}'), $6) RETURNING id",
    )
    .bind(access.team.id)
    .bind(&change.name)
    .bind(&change.description)
    .bind(&change.query)
    .bind(&change.tags)
    .bind(access.user_id)
    .fetch_one(&mut *db)
    .await
    .map_err(taken)?;
    log(
        &mut db,
        &access,
        "ExperimentSavedMetric",
        id,
        "created",
        change.name.as_deref(),
    )
    .await?;
    let metric = find(&mut db, access.team.id, id).await?;
    db.commit().await?;
    Ok((StatusCode::CREATED, Json(metric)))
}

/// Changes a shared metric, in all experiments that use it.
#[utoipa::path(patch, path = "/api/projects/{team_id}/experiment_saved_metrics/{id}",
    operation_id = "updateExperimentSavedMetric", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = SavedMetricChange,
    responses((status = 200, body = SavedMetric)))]
pub async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(mut change): Input<SavedMetricChange>,
) -> Result<Json<SavedMetric>, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let mut db = context.postgres.begin().await?;
    let before = find(&mut db, access.team.id, id).await?;
    if let Some(query) = change.query.as_mut().and_then(Value::as_object_mut) {
        query.insert("uuid".into(), before.query["uuid"].clone());
    }
    check(&mut change)?;
    sqlx::query(
        "UPDATE experiment_saved_metrics SET name = coalesce($3, name), \
         description = coalesce($4, description), query = coalesce($5, query), \
         tags = coalesce($6, tags), updated_at = now() WHERE team_id = $1 AND id = $2",
    )
    .bind(access.team.id)
    .bind(id)
    .bind(&change.name)
    .bind(&change.description)
    .bind(&change.query)
    .bind(&change.tags)
    .execute(&mut *db)
    .await
    .map_err(taken)?;
    let metric = find(&mut db, access.team.id, id).await?;
    log(
        &mut db,
        &access,
        "ExperimentSavedMetric",
        id,
        "updated",
        Some(&metric.name),
    )
    .await?;
    db.commit().await?;
    Ok(Json(metric))
}

/// Deletes a shared metric, also from its experiments.
#[utoipa::path(delete, path = "/api/projects/{team_id}/experiment_saved_metrics/{id}",
    operation_id = "deleteExperimentSavedMetric", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), responses((status = 204)))]
pub async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let mut db = context.postgres.begin().await?;
    let name: Option<String> = sqlx::query_scalar(
        "DELETE FROM experiment_saved_metrics WHERE team_id = $1 AND id = $2 RETURNING name",
    )
    .bind(access.team.id)
    .bind(id)
    .fetch_optional(&mut *db)
    .await?;
    let name = name.ok_or(ApiError::NotFound)?;
    log(
        &mut db,
        &access,
        "ExperimentSavedMetric",
        id,
        "deleted",
        Some(&name),
    )
    .await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
