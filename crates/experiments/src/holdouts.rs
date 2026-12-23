//! Holdouts: people who are kept out of several experiments.

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_flags::api::{Input, Page, PageQuery, Params, QueryOf};
use app_flags::edit::{self, FlagChange};
use app_flags::store::store;
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};

use crate::http::{access, log};
use crate::record::user_json;

const TAG: &str = "experiment_holdouts";

const COLUMNS: &str = concat!(
    "id, name, description, filters, created_at, updated_at, ",
    user_json!("experiment_holdouts.created_by")
);

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct Holdout {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    /// One condition, whose `rollout_percentage` is the share of people kept out.
    #[schema(value_type = Vec<Object>)]
    pub filters: Value,
    #[schema(value_type = Option<Object>)]
    pub created_by: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct HoldoutChange {
    name: Option<String>,
    description: Option<String>,
    #[schema(value_type = Option<Vec<Object>>)]
    filters: Option<Value>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
}

pub async fn find_many(
    db: &mut PgConnection,
    team: TeamId,
    ids: &[i64],
) -> Result<Vec<Holdout>, ApiError> {
    let sql =
        format!("SELECT {COLUMNS} FROM experiment_holdouts WHERE team_id = $1 AND id = ANY($2)");
    let found = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(team)
        .bind(ids);
    Ok(found.fetch_all(db).await?)
}

fn check(change: &HoldoutChange) -> Result<(), ApiError> {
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
    let Some(filters) = &change.filters else {
        return Ok(());
    };
    let share = filters[0]["rollout_percentage"].as_f64();
    match share.is_some_and(|share| (0.0..=100.0).contains(&share)) {
        true => Ok(()),
        false => Err(ApiError::invalid(
            "filters",
            "A holdout needs a condition with a rollout_percentage between 0 and 100.",
        )),
    }
}

/// Every condition gives the variant that stands for the holdout.
fn normalized(id: i64, filters: &Value) -> Value {
    let mut filters = filters.clone();
    for condition in filters.as_array_mut().into_iter().flatten() {
        if let Some(condition) = condition.as_object_mut() {
            condition.insert("variant".into(), format!("holdout-{id}").into());
            condition.entry("properties").or_insert_with(|| json!([]));
        }
    }
    filters
}

/// Lists the holdouts of a project.
#[utoipa::path(get, path = "/api/projects/{team_id}/experiment_holdouts",
    operation_id = "listExperimentHoldouts", tag = TAG,
    params(("team_id" = i64, Path), ListQuery), responses((status = 200, body = Page<Holdout>)))]
pub async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ListQuery>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<Holdout>>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let page = PageQuery::new(query.limit, query.offset)?;
    let sql = format!(
        "SELECT {COLUMNS} FROM experiment_holdouts WHERE team_id = $1 \
         ORDER BY created_at DESC, id DESC LIMIT $2 OFFSET $3"
    );
    let rows = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(access.team.id)
        .bind(page.limit)
        .bind(page.offset)
        .fetch_all(&context.postgres);
    let count = sqlx::query_scalar("SELECT count(*) FROM experiment_holdouts WHERE team_id = $1")
        .bind(access.team.id)
        .fetch_one(&context.postgres);
    let (rows, count) = tokio::try_join!(rows, count)?;
    Ok(Json(page.answer(&context, &uri, count, rows)))
}

/// Returns a holdout.
#[utoipa::path(get, path = "/api/projects/{team_id}/experiment_holdouts/{id}",
    operation_id = "getExperimentHoldout", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Holdout)))]
pub async fn get(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<Holdout>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let mut db = context.postgres.acquire().await?;
    let found = find_many(&mut db, access.team.id, &[id]).await?;
    found.into_iter().next().map(Json).ok_or(ApiError::NotFound)
}

/// Creates a holdout.
#[utoipa::path(post, path = "/api/projects/{team_id}/experiment_holdouts",
    operation_id = "createExperimentHoldout", tag = TAG, params(("team_id" = i64, Path)),
    request_body = HoldoutChange, responses((status = 201, body = Holdout)))]
pub async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(change): Input<HoldoutChange>,
) -> Result<(StatusCode, Json<Holdout>), ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let change = HoldoutChange {
        name: Some(change.name.unwrap_or_default()),
        filters: Some(change.filters.unwrap_or_else(|| json!([]))),
        ..change
    };
    check(&change)?;
    let mut db = context.postgres.begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO experiment_holdouts (team_id, name, description, created_by) \
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(access.team.id)
    .bind(&change.name)
    .bind(&change.description)
    .bind(access.user_id)
    .fetch_one(&mut *db)
    .await?;
    let filters = normalized(id, change.filters.as_ref().unwrap_or(&Value::Null));
    sqlx::query("UPDATE experiment_holdouts SET filters = $2 WHERE id = $1")
        .bind(id)
        .bind(filters)
        .execute(&mut *db)
        .await?;
    log(
        &mut db,
        &access,
        "ExperimentHoldout",
        id,
        "created",
        change.name.as_deref(),
    )
    .await?;
    let holdout = find_many(&mut db, access.team.id, &[id]).await?;
    db.commit().await?;
    let holdout = holdout.into_iter().next().ok_or(ApiError::NotFound)?;
    Ok((StatusCode::CREATED, Json(holdout)))
}

/// Sets the share in the flags of all experiments with this holdout. `None` takes the
/// holdout out of them.
async fn update_flags(
    db: &mut PgConnection,
    context: &Context,
    access: &app_core::auth::TeamAccess,
    id: i64,
    share: Option<&Value>,
) -> Result<(), ApiError> {
    let flags: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT f.id FROM experiments e JOIN feature_flags f ON f.id = e.feature_flag_id \
         WHERE e.team_id = $1 AND e.holdout_id = $2 AND f.deleted_at IS NULL \
         AND f.filters -> 'holdout' ->> 'id' = $2::text ORDER BY f.id",
    )
    .bind(access.team.id)
    .bind(id)
    .fetch_all(&mut *db)
    .await?;
    for flag in flags {
        let holdout = match share {
            Some(share) => json!({"id": id, "exclusion_percentage": share}),
            None => Value::Null,
        };
        let change = FlagChange {
            filters: Some(Map::from_iter([("holdout".to_owned(), holdout)])),
            ..FlagChange::default()
        };
        edit::update(db, context, &access.team, access.user_id, flag, change).await?;
    }
    Ok(())
}

/// Changes a holdout, also in the flags of its experiments.
#[utoipa::path(patch, path = "/api/projects/{team_id}/experiment_holdouts/{id}",
    operation_id = "updateExperimentHoldout", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = HoldoutChange,
    responses((status = 200, body = Holdout)))]
pub async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(change): Input<HoldoutChange>,
) -> Result<Json<Holdout>, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    check(&change)?;
    let mut db = context.postgres.begin().await?;
    let filters = change
        .filters
        .as_ref()
        .map(|filters| normalized(id, filters));
    let sql = format!(
        "UPDATE experiment_holdouts SET name = coalesce($3, name), \
         description = coalesce($4, description), filters = coalesce($5, filters), \
         updated_at = now() WHERE team_id = $1 AND id = $2 RETURNING {COLUMNS}"
    );
    let holdout: Option<Holdout> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(access.team.id)
        .bind(id)
        .bind(&change.name)
        .bind(&change.description)
        .bind(&filters)
        .fetch_optional(&mut *db)
        .await?;
    let holdout = holdout.ok_or(ApiError::NotFound)?;
    if filters.is_some() {
        let share = &holdout.filters[0]["rollout_percentage"];
        update_flags(&mut db, &context, &access, id, Some(share)).await?;
    }
    log(
        &mut db,
        &access,
        "ExperimentHoldout",
        id,
        "updated",
        Some(&holdout.name),
    )
    .await?;
    db.commit().await?;
    store().changed(access.team.id);
    Ok(Json(holdout))
}

/// Deletes a holdout. Its people take part in the experiments from then on.
#[utoipa::path(delete, path = "/api/projects/{team_id}/experiment_holdouts/{id}",
    operation_id = "deleteExperimentHoldout", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), responses((status = 204)))]
pub async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let mut db = context.postgres.begin().await?;
    update_flags(&mut db, &context, &access, id, None).await?;
    let name: Option<String> = sqlx::query_scalar(
        "DELETE FROM experiment_holdouts WHERE team_id = $1 AND id = $2 RETURNING name",
    )
    .bind(access.team.id)
    .bind(id)
    .fetch_optional(&mut *db)
    .await?;
    let name = name.ok_or(ApiError::NotFound)?;
    log(
        &mut db,
        &access,
        "ExperimentHoldout",
        id,
        "deleted",
        Some(&name),
    )
    .await?;
    db.commit().await?;
    store().changed(access.team.id);
    Ok(StatusCode::NO_CONTENT)
}
