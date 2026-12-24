//! Notes on charts, such as releases.

use app_core::activity::{self, Entry};
use app_core::auth::{Scope as AuthScope, TeamAccess};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::{Input, Page, PageQuery, Params, QueryOf, contains_pattern};
use app_core::ids::TeamId;
use app_core::user_json;
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};

use crate::present;

const TAG: &str = "annotations";
const READ: AuthScope = AuthScope::read("annotation");
const WRITE: AuthScope = AuthScope::write("annotation");

/// Where a note is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum AnnotationScope {
    /// On one insight.
    DashboardItem,
    /// On all insights of one dashboard.
    Dashboard,
    Project,
    Organization,
}

#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct Annotation {
    pub id: i64,
    pub content: String,
    /// The time on the chart.
    pub date_marker: DateTime<Utc>,
    pub scope: AnnotationScope,
    /// Id of the insight.
    pub dashboard_item: Option<i64>,
    pub insight_short_id: Option<String>,
    pub insight_name: Option<String>,
    pub dashboard_id: Option<i64>,
    pub dashboard_name: Option<String>,
    pub emoji: Option<String>,
    /// Not shown in the app.
    pub hidden_in_user_interface: bool,
    #[schema(value_type = Option<Object>)]
    pub created_by: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// As in `scope`.
macro_rules! scope {
    () => {
        "CASE WHEN a.insight_id IS NOT NULL THEN 'dashboard_item' \
         WHEN a.dashboard_id IS NOT NULL THEN 'dashboard' \
         WHEN a.project_id IS NOT NULL THEN 'project' ELSE 'organization' END"
    };
}

/// `$1` is the organisation and `$2` the project.
macro_rules! select {
    () => {
        concat!(
            "SELECT a.id, a.content, a.date_marker, ",
            scope!(),
            " AS scope, a.insight_id AS dashboard_item, i.short_id AS insight_short_id, ",
            "nullif(i.name, '') AS insight_name, a.dashboard_id, d.name AS dashboard_name, ",
            "a.emoji, a.hidden AS hidden_in_user_interface, a.created_at, a.updated_at, ",
            user_json!("a.created_by"),
            " AS created_by FROM annotations a LEFT JOIN insights i ON i.id = a.insight_id ",
            "LEFT JOIN dashboards d ON d.id = a.dashboard_id ",
            "WHERE a.organization_id = $1 AND (a.project_id = $2 OR a.project_id IS NULL) ",
            "AND a.deleted_at IS NULL"
        )
    };
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Filters {
    /// In the text.
    search: Option<String>,
    scope: Option<AnnotationScope>,
    /// Only notes at or after this time.
    date_from: Option<DateTime<Utc>>,
    /// Only notes before this time.
    date_to: Option<DateTime<Utc>>,
    /// Also leaves out notes of other insights.
    dashboard_item: Option<i64>,
    /// Also leaves out notes of other dashboards.
    dashboard_id: Option<i64>,
    /// At most 1,000; 100 if not given.
    limit: Option<i64>,
    offset: Option<i64>,
}

/// Notes of the project and of the whole organisation, newest first. With
/// `dashboard_item` or `dashboard_id` only what is shown there.
#[utoipa::path(get, path = "/api/projects/{team_id}/annotations",
    operation_id = "listAnnotations", tag = TAG, params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = Page<Annotation>), (status = 400, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(filters): QueryOf<Filters>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<Annotation>>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    let page = PageQuery::new(filters.limit, filters.offset)?;
    let search = filters.search.as_deref().map(str::trim);
    let pattern = search.filter(|t| !t.is_empty()).map(contains_pattern);
    let place = filters.dashboard_item.is_some() || filters.dashboard_id.is_some();
    macro_rules! chosen {
        () => {
            concat!(
                select!(),
                " AND ($3::text IS NULL OR a.content ILIKE $3) AND ($4::text IS NULL OR $4 = ",
                scope!(),
                ") AND ($5::timestamptz IS NULL OR a.date_marker >= $5) ",
                "AND ($6::timestamptz IS NULL OR a.date_marker < $6) ",
                "AND (NOT $7 OR a.insight_id = $8 OR a.insight_id IS NULL ",
                "AND (a.dashboard_id = $9 OR a.dashboard_id IS NULL))"
            )
        };
    }
    macro_rules! bind {
        ($query:expr) => {
            $query
                .bind(access.team.organization_id)
                .bind(access.team.project_id)
                .bind(&pattern)
                .bind(filters.scope)
                .bind(filters.date_from)
                .bind(filters.date_to)
                .bind(place)
                .bind(filters.dashboard_item)
                .bind(filters.dashboard_id)
        };
    }
    let count = concat!("SELECT count(*) FROM (", chosen!(), ") AS found");
    let rows = concat!(
        chosen!(),
        " ORDER BY a.date_marker DESC, a.id DESC LIMIT $10 OFFSET $11"
    );
    let count = bind!(sqlx::query_scalar(count));
    let rows = bind!(sqlx::query_as(rows))
        .bind(page.limit)
        .bind(page.offset);
    let (count, rows) = tokio::try_join!(
        count.fetch_one(&context.postgres),
        rows.fetch_all(&context.postgres)
    )?;
    Ok(Json(page.answer(&context, &uri, count, rows)))
}

async fn one(
    db: impl sqlx::PgExecutor<'_>,
    access: &TeamAccess,
    id: i64,
) -> Result<Annotation, ApiError> {
    let row = sqlx::query_as(concat!(select!(), " AND a.id = $3"))
        .bind(access.team.organization_id)
        .bind(access.team.project_id)
        .bind(id);
    Ok(row.fetch_one(db).await?)
}

#[utoipa::path(get, path = "/api/projects/{team_id}/annotations/{id}",
    operation_id = "getAnnotation", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Annotation), (status = 404, body = ErrorBody)))]
pub async fn read(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<Annotation>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    Ok(Json(one(&context.postgres, &access, id).await?))
}

/// What can be set. Whatever is left out stays.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct AnnotationChange {
    content: Option<String>,
    /// Now, if a new one does not say.
    date_marker: Option<DateTime<Utc>>,
    /// If a new one does not say: where the insight or dashboard is, else the project.
    scope: Option<AnnotationScope>,
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<i64>)]
    dashboard_item: Option<Option<i64>>,
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<i64>)]
    dashboard_id: Option<Option<i64>>,
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    emoji: Option<Option<String>>,
    hidden_in_user_interface: Option<bool>,
    /// True deletes the note. For a day, false brings it back.
    deleted: Option<bool>,
}

struct Place {
    project: Option<i64>,
    dashboard: Option<i64>,
    insight: Option<i64>,
}

impl AnnotationChange {
    fn check(&self) -> Result<(), ApiError> {
        if let Some(content) = &self.content
            && !(1..=8_192).contains(&content.trim().chars().count())
        {
            let detail = "Must have 1 to 8192 characters.";
            return Err(ApiError::invalid("content", detail));
        }
        let emoji = self.emoji.iter().flatten();
        if emoji.into_iter().any(|emoji| emoji.chars().count() > 16) {
            return Err(ApiError::invalid("emoji", "Is too long."));
        }
        Ok(())
    }

    /// Where the note goes, checked for being in the project.
    async fn place(
        &self,
        db: &mut PgConnection,
        access: &TeamAccess,
        old: Option<&Annotation>,
    ) -> Result<Place, ApiError> {
        let insight = self.dashboard_item;
        let insight = insight.unwrap_or_else(|| old.and_then(|old| old.dashboard_item));
        let dashboard = self.dashboard_id;
        let dashboard = dashboard.unwrap_or_else(|| old.and_then(|old| old.dashboard_id));
        let scope = self.scope.or(old.map(|old| old.scope));
        let scope = scope.unwrap_or(match (insight, dashboard) {
            (Some(_), _) => AnnotationScope::DashboardItem,
            (None, Some(_)) => AnnotationScope::Dashboard,
            _ => AnnotationScope::Project,
        });
        let project = access.team.project_id;
        let mut place = Place {
            project: Some(project.0),
            dashboard: None,
            insight: None,
        };
        let (attr, sql, id) = match scope {
            AnnotationScope::Project => return Ok(place),
            AnnotationScope::Organization => {
                place.project = None;
                return Ok(place);
            }
            AnnotationScope::DashboardItem => {
                place.insight = insight;
                let sql = "SELECT EXISTS (SELECT FROM insights x JOIN teams t ON t.id = x.team_id
                    WHERE x.id = $1 AND t.project_id = $2 AND x.deleted_at IS NULL)";
                ("dashboard_item", sql, insight)
            }
            AnnotationScope::Dashboard => {
                place.dashboard = dashboard;
                let sql = "SELECT EXISTS (SELECT FROM dashboards x JOIN teams t ON t.id = x.team_id
                    WHERE x.id = $1 AND t.project_id = $2 AND x.deleted_at IS NULL)";
                ("dashboard_id", sql, dashboard)
            }
        };
        let id = id.ok_or_else(|| ApiError::invalid(attr, "Needed for this scope."))?;
        let query = sqlx::query_scalar(sql).bind(id).bind(project);
        match query.fetch_one(db).await? {
            true => Ok(place),
            false => Err(ApiError::invalid(attr, "Does not exist.")),
        }
    }
}

async fn log(
    db: &mut PgConnection,
    access: &TeamAccess,
    id: i64,
    action: &str,
) -> Result<(), ApiError> {
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope: "Annotation",
        item: &id.to_string(),
        action,
        detail: json!({}),
    };
    Ok(activity::record(db, entry).await?)
}

#[utoipa::path(post, path = "/api/projects/{team_id}/annotations",
    operation_id = "createAnnotation", tag = TAG, params(("team_id" = i64, Path)),
    request_body = AnnotationChange,
    responses((status = 201, body = Annotation), (status = 400, body = ErrorBody)))]
pub async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(change): Input<AnnotationChange>,
) -> Result<(StatusCode, Json<Annotation>), ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    change.check()?;
    let Some(content) = &change.content else {
        return Err(ApiError::invalid("content", "This field is required."));
    };
    let mut transaction = context.postgres.begin().await?;
    let place = change.place(&mut transaction, &access, None).await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO annotations (organization_id, project_id, dashboard_id, insight_id, content,
             date_marker, emoji, hidden, created_by)
         VALUES ($1, $2, $3, $4, $5, coalesce($6, now()), $7, $8, $9) RETURNING id",
    )
    .bind(access.team.organization_id)
    .bind(place.project)
    .bind(place.dashboard)
    .bind(place.insight)
    .bind(content.trim())
    .bind(change.date_marker)
    .bind(change.emoji.flatten().filter(|emoji| !emoji.is_empty()))
    .bind(change.hidden_in_user_interface.unwrap_or(false))
    .bind(access.user_id)
    .fetch_one(&mut *transaction)
    .await?;
    log(&mut transaction, &access, id, "created").await?;
    let row = one(&mut *transaction, &access, id).await?;
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(row)))
}

#[utoipa::path(patch, path = "/api/projects/{team_id}/annotations/{id}",
    operation_id = "updateAnnotation", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = AnnotationChange,
    responses((status = 200, body = Annotation), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(change): Input<AnnotationChange>,
) -> Result<Json<Annotation>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    change.check()?;
    let mut transaction = context.postgres.begin().await?;
    if change.deleted == Some(false) {
        restore(&mut transaction, &access, id).await?;
    }
    let old = one(&mut *transaction, &access, id).await?;
    if change.deleted == Some(true) {
        remove(&mut transaction, &access, id).await?;
        transaction.commit().await?;
        return Ok(Json(old));
    }
    let moves =
        change.scope.is_some() || change.dashboard_item.is_some() || change.dashboard_id.is_some();
    let place = match moves {
        true => Some(change.place(&mut transaction, &access, Some(&old)).await?),
        false => None,
    };
    let to = place.as_ref();
    sqlx::query(
        "UPDATE annotations SET content = coalesce($2, content),
             date_marker = coalesce($3, date_marker), hidden = coalesce($4, hidden),
             emoji = CASE WHEN $5 THEN $6 ELSE emoji END,
             project_id = CASE WHEN $7 THEN $8 ELSE project_id END,
             dashboard_id = CASE WHEN $7 THEN $9 ELSE dashboard_id END,
             insight_id = CASE WHEN $7 THEN $10 ELSE insight_id END, updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(change.content.as_deref().map(str::trim))
    .bind(change.date_marker)
    .bind(change.hidden_in_user_interface)
    .bind(change.emoji.is_some())
    .bind(change.emoji.flatten().filter(|emoji| !emoji.is_empty()))
    .bind(place.is_some())
    .bind(to.and_then(|place| place.project))
    .bind(to.and_then(|place| place.dashboard))
    .bind(to.and_then(|place| place.insight))
    .execute(&mut *transaction)
    .await?;
    log(&mut transaction, &access, id, "updated").await?;
    let row = one(&mut *transaction, &access, id).await?;
    transaction.commit().await?;
    Ok(Json(row))
}

/// After the check that it is visible.
async fn remove(db: &mut PgConnection, access: &TeamAccess, id: i64) -> Result<(), ApiError> {
    sqlx::query("UPDATE annotations SET deleted_at = now() WHERE id = $1 AND organization_id = $2")
        .bind(id)
        .bind(access.team.organization_id)
        .execute(&mut *db)
        .await?;
    // Those that nobody has wanted back.
    sqlx::query(
        "DELETE FROM annotations
         WHERE organization_id = $1 AND deleted_at < now() - interval '1 day'",
    )
    .bind(access.team.organization_id)
    .execute(&mut *db)
    .await?;
    log(db, access, id, "deleted").await
}

/// One that is not deleted stays as it is.
async fn restore(db: &mut PgConnection, access: &TeamAccess, id: i64) -> Result<(), ApiError> {
    let restored = sqlx::query(
        "UPDATE annotations SET deleted_at = NULL WHERE id = $1 AND organization_id = $2
            AND (project_id = $3 OR project_id IS NULL) AND deleted_at IS NOT NULL",
    )
    .bind(id)
    .bind(access.team.organization_id)
    .bind(access.team.project_id)
    .execute(&mut *db)
    .await?;
    match restored.rows_affected() {
        0 => Ok(()),
        _ => log(db, access, id, "restored").await,
    }
}

#[utoipa::path(delete, path = "/api/projects/{team_id}/annotations/{id}",
    operation_id = "deleteAnnotation", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
pub async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let mut transaction = context.postgres.begin().await?;
    one(&mut *transaction, &access, id).await?;
    remove(&mut transaction, &access, id).await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
