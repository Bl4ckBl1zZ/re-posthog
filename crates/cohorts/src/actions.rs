use app_core::activity::{self, Entry};
use app_core::auth::{Scope, TeamAccess};
use app_core::clickhouse::turn;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::{Input, Page, PageQuery, Params, QueryOf, contains_pattern};
use app_core::ids::{ProjectId, TeamId};
use app_core::json::Document;
use app_core::user_json;
use app_query::engine::{QueryError, load_target};
use app_query::execute::{Database, Limits, execute};
use app_query::hogql::ast::{ArithmeticOp, CompareOp, IntervalUnit};
use app_query::hogql::build::{self, Order, arithmetic, call, compare, field, interval, select};
use app_query::hogql::{Options, compile};
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use tokio::sync::Semaphore;
use utoipa::{IntoParams, ToSchema};

use crate::{clean_tags, present};

const TAG: &str = "actions";
const READ: Scope = Scope::read("action");
const WRITE: Scope = Scope::write("action");
const MAX_STEPS: usize = 100;
/// Previews at the same time, for all projects: each reads all events of a week.
static ROOM: Semaphore = Semaphore::const_new(2);

/// One way to match. All that is given must fit the event. `selector`, `tag_name`,
/// `text` and `href` only count for `$autocapture`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct ActionStep {
    #[serde(skip_serializing_if = "Option::is_none")]
    event: Option<String>,
    /// Property filters.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<Object>>)]
    properties: Option<Vec<Value>>,
    /// CSS selector.
    #[serde(skip_serializing_if = "Option::is_none")]
    selector: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tag_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    /// `exact`, `contains` or `regex`; `exact` if not given.
    #[serde(skip_serializing_if = "Option::is_none")]
    text_matching: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    href: Option<String>,
    /// `exact`, `contains` or `regex`; `exact` if not given.
    #[serde(skip_serializing_if = "Option::is_none")]
    href_matching: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    /// `exact`, `contains` or `regex`; `contains` if not given.
    #[serde(skip_serializing_if = "Option::is_none")]
    url_matching: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct Action {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    /// Any of them has to match.
    #[schema(value_type = Vec<ActionStep>)]
    #[sqlx(try_from = "Document")]
    pub steps: sqlx::types::Json<Vec<Value>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[schema(value_type = Option<Object>)]
    pub created_by: Option<Value>,
    pub deleted: bool,
    pub pinned_at: Option<DateTime<Utc>>,
}

macro_rules! columns {
    () => {
        concat!(
            "id, name, description, tags, steps, created_at, updated_at, pinned_at, ",
            "deleted_at IS NOT NULL AS deleted, ",
            user_json!("actions.created_by"),
            " AS created_by"
        )
    };
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Filters {
    /// In the name or description.
    search: Option<String>,
    /// At most 1,000; 100 if not given.
    limit: Option<i64>,
    offset: Option<i64>,
}

/// Pinned ones first, then by name.
#[utoipa::path(get, path = "/api/projects/{team_id}/actions", operation_id = "listActions",
    tag = TAG, params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = Page<Action>), (status = 400, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(filters): QueryOf<Filters>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<Action>>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    let page = PageQuery::new(filters.limit, filters.offset)?;
    let search = filters.search.as_deref().map(str::trim);
    let pattern = search.filter(|t| !t.is_empty()).map(contains_pattern);
    macro_rules! chosen {
        () => {
            " FROM actions WHERE project_id = $1 AND deleted_at IS NULL \
             AND ($2::text IS NULL OR name ILIKE $2 OR description ILIKE $2)"
        };
    }
    let count = sqlx::query_scalar(concat!("SELECT count(*)", chosen!()))
        .bind(access.team.project_id)
        .bind(&pattern);
    let rows = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        chosen!(),
        " ORDER BY pinned_at IS NULL, name ILIKE $2 DESC, lower(name), id LIMIT $3 OFFSET $4"
    ))
    .bind(access.team.project_id)
    .bind(&pattern)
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
    project: ProjectId,
    id: i64,
) -> Result<Action, ApiError> {
    let row = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM actions WHERE project_id = $1 AND id = $2"
    ));
    Ok(row.bind(project).bind(id).fetch_one(db).await?)
}

#[utoipa::path(get, path = "/api/projects/{team_id}/actions/{id}", operation_id = "getAction",
    tag = TAG, params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Action), (status = 404, body = ErrorBody)))]
pub async fn read(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<Action>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    Ok(Json(
        one(&context.postgres, access.team.project_id, id).await?,
    ))
}

/// What can be set. Whatever is left out stays.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct ActionChange {
    name: Option<String>,
    description: Option<String>,
    tags: Option<Vec<String>>,
    steps: Option<Vec<ActionStep>>,
    /// True deletes the action, false brings it back.
    deleted: Option<bool>,
    /// Pinned actions come first. Null: not pinned.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<DateTime<Utc>>)]
    pinned_at: Option<Option<DateTime<Utc>>>,
}

/// Checks the change, also by making a query from the steps.
async fn check(
    context: &Context,
    access: &TeamAccess,
    change: &ActionChange,
) -> Result<Option<Value>, ApiError> {
    if let Some(name) = &change.name
        && !(1..=400).contains(&name.trim().chars().count())
    {
        return Err(ApiError::invalid("name", "Must have 1 to 400 characters."));
    }
    let Some(steps) = &change.steps else {
        return Ok(None);
    };
    if steps.len() > MAX_STEPS {
        return Err(ApiError::invalid("steps", "An action can have 100 steps."));
    }
    for step in steps {
        for kind in [&step.text_matching, &step.href_matching, &step.url_matching] {
            let kind = kind.as_deref().unwrap_or("exact");
            if !["exact", "contains", "regex"].contains(&kind) {
                let detail = "Matching must be exact, contains or regex.";
                return Err(ApiError::invalid("steps", detail));
            }
        }
    }
    let steps = serde_json::to_value(steps).map_err(ApiError::internal)?;
    let target = load_target(&context.postgres, &*context.persons, access.team.clone()).await?;
    let checked = target.action("events", &steps);
    checked.map_err(|error| ApiError::invalid("steps", error.describe("")))?;
    Ok(Some(steps))
}

/// Two with the same name cannot be told apart in the pickers.
async fn check_name(
    db: &mut PgConnection,
    project: ProjectId,
    name: &str,
    id: Option<i64>,
) -> Result<(), ApiError> {
    // Two at the same time wait for each other.
    sqlx::query("SELECT FROM projects WHERE id = $1 FOR NO KEY UPDATE")
        .bind(project)
        .execute(&mut *db)
        .await?;
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM actions WHERE project_id = $1 AND name = $2
             AND deleted_at IS NULL AND id IS DISTINCT FROM $3)",
    )
    .bind(project)
    .bind(name)
    .bind(id)
    .fetch_one(db)
    .await?;
    match taken {
        true => Err(ApiError::Invalid {
            code: "unique",
            detail: "This project already has an action with this name.".into(),
            attr: Some("name".into()),
        }),
        false => Ok(()),
    }
}

async fn log(
    db: &mut PgConnection,
    access: &TeamAccess,
    row: &Action,
    action: &str,
) -> Result<(), ApiError> {
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope: "Action",
        item: &row.id.to_string(),
        action,
        detail: json!({"name": row.name}),
    };
    Ok(activity::record(db, entry).await?)
}

#[utoipa::path(post, path = "/api/projects/{team_id}/actions", operation_id = "createAction",
    tag = TAG, params(("team_id" = i64, Path)), request_body = ActionChange,
    responses((status = 201, body = Action), (status = 400, body = ErrorBody)))]
pub async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(change): Input<ActionChange>,
) -> Result<(StatusCode, Json<Action>), ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let steps = check(&context, &access, &change).await?;
    let Some(name) = change.name else {
        return Err(ApiError::invalid("name", "This field is required."));
    };
    let mut transaction = context.postgres.begin().await?;
    let project = access.team.project_id;
    check_name(&mut transaction, project, name.trim(), None).await?;
    let row = sqlx::query_as(concat!(
        "INSERT INTO actions (project_id, name, description, tags, steps, pinned_at, created_by) ",
        "VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING ",
        columns!()
    ))
    .bind(project)
    .bind(name.trim())
    .bind(change.description.unwrap_or_default())
    .bind(clean_tags(change.tags.unwrap_or_default())?)
    .bind(steps.unwrap_or_else(|| json!([])))
    .bind(change.pinned_at.flatten())
    .bind(access.user_id)
    .fetch_one(&mut *transaction)
    .await?;
    log(&mut transaction, &access, &row, "created").await?;
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(row)))
}

/// Changes an action. `deleted` deletes it and brings it back.
#[utoipa::path(patch, path = "/api/projects/{team_id}/actions/{id}",
    operation_id = "updateAction", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = ActionChange,
    responses((status = 200, body = Action), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(change): Input<ActionChange>,
) -> Result<Json<Action>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let steps = check(&context, &access, &change).await?;
    let project = access.team.project_id;
    let mut transaction = context.postgres.begin().await?;
    let old = one(&mut *transaction, project, id).await?;
    let name = change.name.as_deref().map_or(&*old.name, str::trim);
    if !change.deleted.unwrap_or(old.deleted) && (name != old.name || old.deleted) {
        check_name(&mut transaction, project, name, Some(id)).await?;
    }
    let row: Action = sqlx::query_as(concat!(
        "UPDATE actions SET name = $3, description = coalesce($4, description), ",
        "tags = coalesce($5, tags), steps = coalesce($6, steps), ",
        "deleted_at = CASE WHEN $7 THEN coalesce(deleted_at, now()) ",
        "WHEN NOT $7 THEN NULL ELSE deleted_at END, ",
        "pinned_at = CASE WHEN $8 THEN $9 ELSE pinned_at END, updated_at = now() ",
        "WHERE project_id = $1 AND id = $2 RETURNING ",
        columns!()
    ))
    .bind(project)
    .bind(id)
    .bind(name)
    .bind(&change.description)
    .bind(change.tags.map(clean_tags).transpose()?)
    .bind(steps)
    .bind(change.deleted)
    .bind(change.pinned_at.is_some())
    .bind(change.pinned_at.flatten())
    .fetch_one(&mut *transaction)
    .await?;
    let what = match (old.deleted, row.deleted) {
        (false, true) => "deleted",
        (true, false) => "restored",
        _ => "updated",
    };
    log(&mut transaction, &access, &row, what).await?;
    transaction.commit().await?;
    Ok(Json(row))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PreviewRequest {
    steps: Vec<ActionStep>,
    /// How far back to look: at most 168, which is a week and what counts if not given.
    hours: Option<i64>,
    /// How many events to show: at most 100, and 10 if not given.
    limit: Option<u32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MatchingEvent {
    uuid: String,
    event: String,
    distinct_id: String,
    person_id: Option<String>,
    timestamp: String,
    /// Of the page.
    url: Option<String>,
    /// Of the element that was clicked.
    text: Option<String>,
    /// The SDK that sent it.
    library: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Preview {
    /// Matching events in that time.
    count: i64,
    /// The newest of them.
    results: Vec<MatchingEvent>,
}

/// Shows which events of the last 7 days, or less, match, before the action is saved.
#[utoipa::path(post, path = "/api/projects/{team_id}/actions/preview",
    operation_id = "previewAction", tag = TAG, params(("team_id" = i64, Path)),
    request_body = PreviewRequest,
    responses((status = 200, body = Preview), (status = 400, body = ErrorBody)))]
pub async fn preview(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(request): Input<PreviewRequest>,
) -> Result<Json<Preview>, ApiError> {
    context.auth.team(&headers, TeamId(team), READ).await?;
    let query = Scope::read("query");
    let access = context.auth.team(&headers, TeamId(team), query).await?;
    let hours = request.hours.unwrap_or(168);
    if !(1..=168).contains(&hours) {
        return Err(ApiError::invalid("hours", "Must be from 1 to 168."));
    }
    let limit = request.limit.unwrap_or(10);
    if !(1..=100).contains(&limit) {
        return Err(ApiError::invalid("limit", "Must be from 1 to 100."));
    }
    let change = ActionChange {
        steps: Some(request.steps),
        ..ActionChange::default()
    };
    let steps = check(&context, &access, &change).await?.unwrap_or_default();
    let target = load_target(&context.postgres, &*context.persons, access.team.clone()).await?;
    let wrong = |error: app_query::hogql::Error| ApiError::invalid("steps", error.describe(""));
    let condition = target.action("events", &steps).map_err(wrong)?;
    let time = || field(["events", "timestamp"]);
    let now = || call("now", []);
    let start = arithmetic(
        ArithmeticOp::Sub,
        now(),
        interval(hours, IntervalUnit::Hour),
    );
    let condition = build::and([
        compare(CompareOp::Gt, time(), start),
        compare(CompareOp::LtEq, time(), now()),
        condition,
    ]);
    let count = select([call("count", [])]).from("events");
    let count = count.filter(condition.clone()).build();
    let texts = field(["events", "elements_chain_texts"]);
    let newest = select([
        call("toString", [field(["events", "uuid"])]),
        field(["events", "event"]),
        field(["events", "distinct_id"]),
        time(),
        field(["events", "properties", "$current_url"]),
        call("arrayElement", [texts, 1.into()]),
        call("toString", [field(["events", "person_id"])]),
        field(["events", "properties", "$lib"]),
    ]);
    let newest = newest.from("events").filter(condition);
    let newest = newest.order_by(time(), Order::Desc).limit(limit).build();
    let database = Database::of(&context);
    let limits = Limits {
        timeout: std::time::Duration::from_secs(20),
        ..Limits::default()
    };
    let run = async |query| {
        let query = compile(&query, &target.environment, &Options::default()).map_err(wrong)?;
        let rows = execute(&database, &query, target.environment.timezone, limits).await;
        rows.map_err(|error| QueryError::from(std::sync::Arc::new(error)).for_reader())
    };
    let _turn = turn(&ROOM).await?;
    let count = run(count).await?;
    let newest = run(newest).await?;
    let results = newest.rows.iter().map(|row| {
        let text = |at: usize| row[at].as_str().filter(|text| !text.is_empty());
        let text = |at| text(at).map(str::to_owned);
        MatchingEvent {
            uuid: text(0).unwrap_or_default(),
            event: text(1).unwrap_or_default(),
            distinct_id: text(2).unwrap_or_default(),
            timestamp: text(3).unwrap_or_default(),
            url: text(4),
            text: text(5),
            person_id: text(6),
            library: text(7),
        }
    });
    Ok(Json(Preview {
        count: count.rows[0][0].as_i64().unwrap_or_default(),
        results: results.collect(),
    }))
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct ActionReference {
    /// `insight`, `experiment`, `cohort`, `destination` or `survey`.
    #[serde(rename = "type")]
    #[sqlx(rename = "type")]
    kind: String,
    id: String,
    name: String,
    /// Of an insight, for its address.
    short_id: Option<String>,
    /// The environment it belongs to. Null if all of the project have it.
    team_id: Option<i64>,
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ActionReferences {
    /// At most 500, the newest first.
    results: Vec<ActionReference>,
}

/// Whether the JSON names the action. Old ones have the id as text. Strict, since otherwise the
/// parts of a list would count as one.
macro_rules! names_it {
    ($column:literal) => {
        concat!(
            "jsonb_path_exists(",
            $column,
            ", 'strict $.** ? (((@.kind == \"ActionsNode\" || @.type == \"actions\") \
                    && (@.id == $id || @.id == $text)) \
                || (@.event_type == \"actions\" && (@.key == $id || @.key == $text)) \
                || (@.seq_event_type == \"actions\" \
                    && (@.seq_event == $id || @.seq_event == $text)))', ",
            "jsonb_build_object('id', $2::bigint, 'text', $2::text), true)"
        )
    };
}

/// Where the action is used, also in the text of SQL insights.
#[utoipa::path(get, path = "/api/projects/{team_id}/actions/{id}/references",
    operation_id = "getActionReferences", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = ActionReferences), (status = 404, body = ErrorBody)))]
pub async fn references(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<ActionReferences>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    let project = access.team.project_id;
    one(&context.postgres, project, id).await?;
    let results = sqlx::query_as(concat!(
        "SELECT * FROM (
         SELECT 'insight' AS type, i.id::text AS id, i.name, i.short_id, i.team_id, ",
        user_json!("i.created_by"),
        " AS created_by, i.created_at
         FROM insights i JOIN teams t ON t.id = i.team_id
         WHERE t.project_id = $1 AND i.deleted_at IS NULL AND (",
        names_it!("i.query"),
        " OR coalesce(i.query #>> '{source,query}', i.query ->> 'query', '')
                 ~ ('matchesAction\\(\\s*' || $2::text || '\\s*\\)'))
         UNION ALL
         SELECT 'experiment', e.id::text, e.name, NULL, e.team_id, ",
        user_json!("e.created_by"),
        ", e.created_at
         FROM experiments e JOIN teams t ON t.id = e.team_id
         WHERE t.project_id = $1 AND e.deleted_at IS NULL AND (",
        names_it!("e.metrics"),
        " OR ",
        names_it!("e.metrics_secondary"),
        " OR ",
        names_it!("e.exposure_criteria"),
        ")
         UNION ALL
         SELECT 'destination', d.id::text, d.name, NULL, d.team_id, ",
        user_json!("d.created_by"),
        ", d.created_at
         FROM destinations d JOIN teams t ON t.id = d.team_id
         WHERE t.project_id = $1 AND d.deleted_at IS NULL
             AND jsonb_path_exists(d.filters,
                 'strict $.actions[*] ? (@.id == $id || @.id == $text)',
                 jsonb_build_object('id', $2::bigint, 'text', $2::text), true)
         UNION ALL
         SELECT 'survey', s.id::text, s.name, NULL, s.team_id, ",
        user_json!("s.created_by"),
        ", s.created_at
         FROM surveys s JOIN teams t ON t.id = s.team_id
         WHERE t.project_id = $1
             AND jsonb_path_exists(s.conditions,
                 'strict $.actions.values[*] ? (@.id == $id || @.id == $text)',
                 jsonb_build_object('id', $2::bigint, 'text', $2::text), true)
         UNION ALL
         SELECT 'cohort', c.id::text, c.name, NULL, NULL, ",
        user_json!("c.created_by"),
        ", c.created_at
         FROM cohorts c WHERE c.project_id = $1 AND c.deleted_at IS NULL AND NOT c.is_static AND ",
        names_it!("c.filters"),
        ") AS found ORDER BY created_at DESC, type, id LIMIT 500"
    ))
    .bind(project)
    .bind(id)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(ActionReferences { results }))
}

/// The same as setting `deleted`.
#[utoipa::path(delete, path = "/api/projects/{team_id}/actions/{id}",
    operation_id = "deleteAction", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
pub async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let change = ActionChange {
        deleted: Some(true),
        ..ActionChange::default()
    };
    let _deleted = update(State(context), Params((team, id)), headers, Input(change)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Makes a copy with another name.
#[utoipa::path(post, path = "/api/projects/{team_id}/actions/{id}/duplicate",
    operation_id = "duplicateAction", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 201, body = Action), (status = 404, body = ErrorBody)))]
pub async fn duplicate(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Action>), ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let project = access.team.project_id;
    let mut transaction = context.postgres.begin().await?;
    let old = one(&mut *transaction, project, id).await?;
    let base: String = old.name.chars().take(380).collect();
    let mut name = format!("{base} (copy)");
    let mut number = 2;
    while check_name(&mut transaction, project, &name, None)
        .await
        .is_err()
    {
        if number > 100 {
            return Err(ApiError::Conflict("There are too many copies.".into()));
        }
        name = format!("{base} (copy {number})");
        number += 1;
    }
    let row = sqlx::query_as(concat!(
        "INSERT INTO actions (project_id, name, description, tags, steps, created_by) ",
        "VALUES ($1, $2, $3, $4, $5, $6) RETURNING ",
        columns!()
    ))
    .bind(project)
    .bind(&name)
    .bind(&old.description)
    .bind(&old.tags)
    .bind(&old.steps)
    .bind(access.user_id)
    .fetch_one(&mut *transaction)
    .await?;
    log(&mut transaction, &access, &row, "created").await?;
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(row)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::Arc;

    use app_core::testing::{self, FakeAuth, FakeTeams};

    use super::*;

    #[tokio::test]
    async fn previews_wait_for_their_turn() {
        let mut context = testing::context();
        testing::seed(&context).await;
        let team = testing::new_team(&context).await;
        let id = team.id.0;
        let teams = FakeTeams(vec![Arc::new(team)]);
        context.auth = Arc::new(FakeAuth(teams.clone()));
        context.teams = Arc::new(teams);
        let ask = || {
            let mut headers = HeaderMap::new();
            headers.insert("authorization", format!("Test {id}").parse().unwrap());
            let step = ActionStep {
                event: Some("buy".into()),
                ..ActionStep::default()
            };
            let request = PreviewRequest {
                steps: vec![step],
                hours: None,
                limit: None,
            };
            preview(State(context.clone()), Params(id), headers, Input(request))
        };
        let places = ROOM.available_permits() as u32;
        let all = ROOM.acquire_many(places).await.unwrap();
        let second = std::time::Duration::from_secs(1);
        let waits = tokio::time::timeout(second, ask()).await;
        assert!(waits.is_err());
        drop(all);
        assert_eq!(ask().await.unwrap().0.count, 0);
    }
}
