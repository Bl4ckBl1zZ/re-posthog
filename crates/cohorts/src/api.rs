//! The endpoints of cohorts, in PostHog's shapes.

use std::collections::BTreeSet;

use app_core::activity::{self, Entry};
use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::event::read_properties;
use app_core::http::{Input, Page, PageQuery, Params, QueryOf, contains_pattern};
use app_core::ids::{ProjectId, TeamId};
use app_core::json::Document;
use app_core::query::{Freshness, QueryRequest};
use app_core::teams::name_of;
use app_core::user_json;
use app_query::engine::{Target, load_target};
use app_query::hogql::{Options, compile};
use axum::Json;
use axum::extract::{FromRequest, Multipart, OriginalUri, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::value::{RawValue, to_raw_value};
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use tokio::sync::Semaphore;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::calculate::{adding, announce, check_query, filling, request};
use crate::import::{self, Added, Column, Ids};
use crate::plan::{self, Known, Missing};
use crate::{criteria, present};

const TAG: &str = "cohorts";
const READ: Scope = Scope::read("cohort");
const WRITE: Scope = Scope::write("cohort");
/// Persons per request, as in PostHog.
const MAX_PERSONS: usize = 1_000;

#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct Cohort {
    pub id: i64,
    pub name: String,
    pub description: String,
    /// Members were chosen once. Otherwise they are found by the criteria in `filters`. A static
    /// one can have criteria too, which were used once when it was made.
    pub is_static: bool,
    #[schema(value_type = Object)]
    #[sqlx(try_from = "Document")]
    pub filters: Value,
    /// Where the members of a static cohort came from.
    #[schema(value_type = Option<Object>)]
    #[sqlx(try_from = "Document")]
    pub query: Option<Value>,
    pub deleted: bool,
    #[schema(value_type = Option<Object>)]
    pub created_by: Option<Value>,
    pub created_at: DateTime<Utc>,
    /// Number of the calculation that queries use. It and what follows are about the
    /// environment in the address.
    pub version: Option<i64>,
    pub pending_version: Option<i64>,
    pub is_calculating: bool,
    pub last_calculation: Option<DateTime<Utc>>,
    /// Failed calculations since the last good one.
    pub errors_calculating: i32,
    pub last_error_message: Option<String>,
    /// The last calculation worked, but not as somebody may expect.
    pub warning: Option<String>,
    /// Members at the last calculation.
    pub count: Option<i64>,
    /// Ids in the last list that was added, and those of them that no person has.
    pub last_import_total_count: Option<i64>,
    pub last_import_unmatched_count: Option<i64>,
}

macro_rules! columns {
    () => {
        concat!(
            "c.id, c.name, c.description, c.is_static, c.filters, ",
            "coalesce(c.query, 'null') AS query, ",
            "c.deleted_at IS NOT NULL AS deleted, c.created_at, ",
            "nullif(k.version, 0) AS version, k.pending_version, ",
            // A process that died does not say so.
            "coalesce(greatest(k.started_at, k.requested_at) > now() - interval '30 minutes', ",
            "k.cohort_id IS NULL AND NOT c.is_static) AS is_calculating, ",
            "k.calculated_at AS last_calculation, coalesce(k.errors, 0) AS errors_calculating, ",
            "k.last_error AS last_error_message, k.warning, ",
            "k.member_count AS count, k.imported AS last_import_total_count, ",
            "k.unmatched AS last_import_unmatched_count, ",
            user_json!("c.created_by"),
            " AS created_by"
        )
    };
}

/// `$1` is the project and `$2` the environment.
macro_rules! tables {
    () => {
        " FROM cohorts c LEFT JOIN cohort_calculations k ON k.cohort_id = c.id AND k.team_id = $2 \
         WHERE c.project_id = $1 "
    };
}

async fn one(
    db: impl sqlx::PgExecutor<'_>,
    access: &TeamAccess,
    id: i64,
) -> Result<Cohort, ApiError> {
    let row = sqlx::query_as(concat!("SELECT ", columns!(), tables!(), "AND c.id = $3"));
    let row = row.bind(access.team.project_id).bind(access.team.id);
    Ok(row.bind(id).fetch_one(db).await?)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Filters {
    /// In the name or description.
    search: Option<String>,
    /// `static` or `dynamic`.
    r#type: Option<String>,
    /// At most 1,000; 100 if not given.
    limit: Option<i64>,
    offset: Option<i64>,
}

/// The newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/cohorts", operation_id = "listCohorts",
    tag = TAG, params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = Page<Cohort>), (status = 400, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(filters): QueryOf<Filters>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<Cohort>>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    let page = PageQuery::new(filters.limit, filters.offset)?;
    let is_static = match filters.r#type.as_deref() {
        None | Some("") => None,
        Some("static") => Some(true),
        Some("dynamic") => Some(false),
        Some(_) => return Err(ApiError::invalid("type", "Must be static or dynamic.")),
    };
    let search = filters.search.as_deref().map(str::trim);
    let pattern = search.filter(|t| !t.is_empty()).map(contains_pattern);
    macro_rules! chosen {
        () => {
            concat!(
                tables!(),
                "AND c.deleted_at IS NULL AND ($3::text IS NULL OR c.name ILIKE $3 \
                 OR c.description ILIKE $3) AND ($4::bool IS NULL OR c.is_static = $4)"
            )
        };
    }
    let count = sqlx::query_scalar(concat!("SELECT count(*)", chosen!()))
        .bind(access.team.project_id)
        .bind(access.team.id)
        .bind(&pattern)
        .bind(is_static);
    let rows = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        chosen!(),
        " ORDER BY c.name ILIKE $3 DESC, c.created_at DESC, c.id DESC LIMIT $5 OFFSET $6"
    ))
    .bind(access.team.project_id)
    .bind(access.team.id)
    .bind(&pattern)
    .bind(is_static)
    .bind(page.limit)
    .bind(page.offset);
    let (count, rows) = tokio::try_join!(
        count.fetch_one(&context.postgres),
        rows.fetch_all(&context.postgres)
    )?;
    Ok(Json(page.answer(&context, &uri, count, rows)))
}

#[utoipa::path(get, path = "/api/projects/{team_id}/cohorts/{id}", operation_id = "getCohort",
    tag = TAG, params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Cohort), (status = 404, body = ErrorBody)))]
pub async fn read(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<Cohort>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    Ok(Json(one(&context.postgres, &access, id).await?))
}

/// What can be set. Whatever is left out stays. PostHog's web app sends a form
/// (`multipart/form-data`) with the file `csv`, which works too.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct CohortChange {
    name: Option<String>,
    description: Option<String>,
    /// Only when the cohort is made.
    is_static: Option<bool>,
    /// A new static cohort gets those who match now, if nothing else says who is in it.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<Object>)]
    filters: Option<Option<Value>>,
    /// A `HogQLQuery` with a column `person_id` or `distinct_id`, or an `ActorsQuery`. Its
    /// persons are added to the new static cohort, or to the static cohort that is changed.
    #[schema(value_type = Option<Object>)]
    query: Option<Value>,
    /// Filters of a dashboard, for a `query` that lists the persons behind one of its tiles.
    /// They become a part of the stored query, so a later change of the dashboard changes
    /// nothing here.
    #[schema(value_type = Option<Object>)]
    filters_override: Option<Value>,
    /// Uuids of persons for the new static cohort.
    #[serde(default, rename = "_create_static_person_ids")]
    person_ids: Vec<Uuid>,
    /// True deletes the cohort, false brings it back.
    deleted: Option<bool>,
    /// The text of a CSV file, whose persons are added to a static cohort. It has distinct
    /// ids, or a header with a column person_id, distinct_id or email.
    #[serde(rename = "csv")]
    text: Option<String>,
    #[serde(skip)]
    csv: Option<Ids>,
}

/// JSON or a form.
pub struct Change(CohortChange);

impl<S: Send + Sync> FromRequest<S> for Change {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let kind = request.headers().get(header::CONTENT_TYPE);
        let is_form = kind
            .and_then(|kind| kind.to_str().ok())
            .is_some_and(|kind| kind.starts_with("multipart/form-data"));
        if !is_form {
            let mut change: CohortChange = Input::from_request(request, state).await?.0;
            if let Some(text) = change.text.take() {
                change.csv = Some(import::read_csv(text.as_bytes())?);
            }
            return Ok(Self(change));
        }
        let wrong = |detail: String| ApiError::Invalid {
            code: "parse_error",
            detail,
            attr: None,
        };
        let form = Multipart::from_request(request, state).await;
        let mut form = form.map_err(|error| wrong(error.body_text()))?;
        let mut change = CohortChange::default();
        while let Some(part) = form
            .next_field()
            .await
            .map_err(|error| wrong(error.body_text()))?
        {
            let name = part.name().unwrap_or_default().to_owned();
            let data: Bytes = part
                .bytes()
                .await
                .map_err(|error| wrong(error.body_text()))?;
            if name == "csv" {
                change.csv = Some(import::read_csv(&data)?);
                continue;
            }
            let text = String::from_utf8_lossy(&data).replace('\0', "");
            match name.as_str() {
                "name" => change.name = Some(text),
                "description" => change.description = Some(text),
                "is_static" => change.is_static = Some(text == "true" || text == "1"),
                // PostHog's web app sends all of them.
                _ => {}
            }
        }
        Ok(Self(change))
    }
}

fn check_name(name: Option<&str>) -> Result<(), ApiError> {
    match name {
        Some(name) if !(1..=400).contains(&name.trim().chars().count()) => {
            Err(ApiError::invalid("name", "Must have 1 to 400 characters."))
        }
        _ => Ok(()),
    }
}

async fn target_of(context: &Context, access: &TeamAccess) -> Result<Target, ApiError> {
    load_target(&context.postgres, &*context.persons, access.team.clone()).await
}

/// Makes the query from the filters, so that only what can be calculated is stored.
async fn check_filters(
    context: &Context,
    target: &Target,
    known: &mut Known,
    id: i64,
    name: &str,
    filters: &Value,
    already_missing: &BTreeSet<Missing>,
) -> Result<(), ApiError> {
    let wrong = |detail: String| ApiError::invalid("filters", detail);
    // One that was copied is shown as text. Saved like that it would start to work.
    if has_huge_text(filters) {
        return Err(wrong(plan::TOO_LARGE.into()));
    }
    criteria::read(filters).map_err(wrong)?;
    known.replace(id, name, filters);
    let made = plan::members(target, known, id);
    let (query, missing) = made.map_err(|error| wrong(error.describe("")))?;
    // Those that were there before must not stand in the way of other changes.
    if let Some(missing) = missing.difference(already_missing).next() {
        return Err(wrong(format!("The {missing} does not exist.")));
    }
    let query = compile(&query, &target.environment, &Options::default());
    query.map(drop).map_err(|error| wrong(error.describe("")))?;
    check_patterns(context, filters).await
}

/// Only the database knows which regular expressions it can read.
/// Whether a text is a number above 1e308.
fn has_huge_text(value: &Value) -> bool {
    match value {
        Value::String(text) => {
            text.ends_with(|c: char| c.is_ascii_digit())
                && text.parse::<f64>().is_ok_and(f64::is_infinite)
        }
        Value::Array(list) => list.iter().any(has_huge_text),
        Value::Object(map) => map.values().any(has_huge_text),
        _ => false,
    }
}

/// Whether there is a criterion in it. Some send empty groups along with a list of persons.
fn has_criteria(value: &Value) -> bool {
    match value.get("values") {
        Some(Value::Array(values)) => values.iter().any(has_criteria),
        _ => value.as_object().is_some_and(|map| !map.is_empty()),
    }
}

async fn check_patterns(context: &Context, filters: &Value) -> Result<(), ApiError> {
    let mut patterns = vec![];
    let mut pending = vec![filters];
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(items) => pending.extend(items),
            Value::Object(items) => {
                let operator = items.get("operator").and_then(Value::as_str);
                if operator.is_some_and(|operator| operator.contains("regex")) {
                    match items.get("value") {
                        Some(Value::Array(list)) => patterns.extend(list),
                        value => patterns.extend(value),
                    }
                }
                pending.extend(items.values());
            }
            _ => {}
        }
    }
    for pattern in patterns.into_iter().filter_map(Value::as_str) {
        let check = context
            .clickhouse_read
            .statement("SELECT match('', {pattern:String})");
        match check.param("pattern", pattern).execute().await {
            Ok(_) => {}
            Err(app_core::clickhouse::Error::Unreachable(_)) => {
                return Err(ApiError::Unavailable("The database is busy.".into()));
            }
            Err(_) => {
                let detail = format!("`{pattern}` is not a regular expression.");
                return Err(ApiError::invalid("filters", detail));
            }
        }
    }
    Ok(())
}

async fn log(
    db: &mut PgConnection,
    access: &TeamAccess,
    cohort: &Cohort,
    action: &str,
) -> Result<(), ApiError> {
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope: "Cohort",
        item: &cohort.id.to_string(),
        action,
        detail: json!({"name": cohort.name}),
    };
    Ok(activity::record(db, entry).await?)
}

/// Calculates the cohort, and those that use it, in all environments.
async fn calculate_all(
    context: &Context,
    db: &mut PgConnection,
    project: ProjectId,
    known: &Known,
    id: i64,
) -> Result<(), ApiError> {
    let teams: Vec<TeamId> = sqlx::query_scalar("SELECT id FROM teams WHERE project_id = $1")
        .bind(project)
        .fetch_all(&mut *db)
        .await?;
    let mut cohorts = vec![id];
    cohorts.extend(known.dependents(id));
    request(context, db, &cohorts, &teams).await
}

/// The cohorts that use a static one follow when its members have changed.
async fn calculate_soon(context: &Context, team: TeamId, ids: &[i64]) -> Result<(), ApiError> {
    let mut transaction = context.postgres.begin().await?;
    request(context, &mut transaction, ids, &[team]).await?;
    Ok(transaction.commit().await?)
}

#[utoipa::path(post, path = "/api/projects/{team_id}/cohorts", operation_id = "createCohort",
    tag = TAG, params(("team_id" = i64, Path)), request_body = CohortChange,
    responses((status = 201, body = Cohort), (status = 400, body = ErrorBody)))]
pub async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    request: Request,
) -> Result<(StatusCode, Json<Cohort>), ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let Change(change) = Change::from_request(request, &()).await?;
    let made = make(&context, &access, change).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

async fn make(
    context: &Context,
    access: &TeamAccess,
    change: CohortChange,
) -> Result<Cohort, ApiError> {
    check_name(change.name.as_deref())?;
    let Some(name) = change.name.as_deref().map(str::trim) else {
        return Err(ApiError::invalid("name", "This field is required."));
    };
    let is_static = change.is_static.unwrap_or(false);
    let project = access.team.project_id;
    let mut known = Known::load(&context.postgres, project).await?;
    let filters = change.filters.flatten().map(criteria::clean);
    let (filters, query) = if is_static {
        if change.person_ids.len() > MAX_PERSONS {
            let detail = "Send at most 1,000 persons at once.";
            return Err(ApiError::invalid("_create_static_person_ids", detail));
        }
        let query = list_query(context, access, change.query, change.filters_override).await?;
        let has_others = query.is_some() || change.csv.is_some() || !change.person_ids.is_empty();
        let filters = filters.filter(|filters| !has_others && has_criteria(&filters["properties"]));
        if let Some(filters) = &filters {
            let missing = BTreeSet::new();
            let target = target_of(context, access).await?;
            check_filters(context, &target, &mut known, 0, name, filters, &missing).await?;
        }
        (filters.unwrap_or_else(|| json!({})), query)
    } else {
        if change.csv.is_some() || !change.person_ids.is_empty() || change.query.is_some() {
            let detail = "Only a static cohort can be made from a list or a query.";
            return Err(ApiError::invalid("is_static", detail));
        }
        let filters =
            filters.ok_or_else(|| ApiError::invalid("filters", "This field is required."))?;
        let missing = BTreeSet::new();
        let target = target_of(context, access).await?;
        check_filters(context, &target, &mut known, 0, name, &filters, &missing).await?;
        (filters, None)
    };
    let mut transaction = context.postgres.begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO cohorts (project_id, name, description, is_static, filters, query, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(project)
    .bind(name)
    .bind(change.description.unwrap_or_default())
    .bind(is_static)
    .bind(&filters)
    .bind(&query)
    .bind(access.user_id)
    .fetch_one(&mut *transaction)
    .await?;
    let made = one(&mut *transaction, access, id).await?;
    log(&mut transaction, access, &made, "created").await?;
    if !is_static {
        calculate_all(context, &mut transaction, project, &known, id).await?;
    }
    transaction.commit().await?;
    if !is_static {
        return Ok(made);
    }
    let persons = change.person_ids.iter().map(Uuid::to_string).collect();
    let persons = Ids {
        column: Column::Person,
        ids: persons,
    };
    let lists = [
        change.csv,
        Some(persons).filter(|list| !list.ids.is_empty()),
    ];
    add_lists(
        context,
        access.team.id,
        id,
        lists.into_iter().flatten().collect(),
    )
    .await?;
    if query.is_some() || filters != json!({}) {
        // The calculation comes after it.
        let mut transaction = context.postgres.begin().await?;
        announce(&mut transaction, &[id], &[access.team.id]).await?;
        let job = filling(id, access.team.id);
        context.jobs.enqueue_in(&mut transaction, job).await?;
        transaction.commit().await?;
    } else {
        calculate_soon(context, access.team.id, &[id]).await?;
    }
    one(&context.postgres, access, id).await
}

/// A query that says who is in a static cohort, with the filters of its dashboard laid over it.
async fn list_query(
    context: &Context,
    access: &TeamAccess,
    query: Option<Value>,
    over: Option<Value>,
) -> Result<Option<Value>, ApiError> {
    let mut query = query.filter(|query| !query.is_null());
    if let Some(over) = over.filter(|over| !over.is_null()) {
        let missing = || ApiError::invalid("filters_override", "This needs a query.");
        let request = QueryRequest {
            query: query.ok_or_else(missing)?,
            filters_override: Some(over),
            variables_override: None,
            freshness: Freshness::Recalculate,
        };
        query = Some(context.query.with_overrides(&request)?);
    }
    if let Some(query) = &query {
        check_query(context, access.team.id, query).await?;
    }
    Ok(query)
}

async fn add_lists(
    context: &Context,
    team: TeamId,
    id: i64,
    lists: Vec<Ids>,
) -> Result<(), ApiError> {
    if lists.is_empty() {
        return Ok(());
    }
    let mut all = Added::default();
    for list in lists {
        let added = import::add(&context.postgres, team, id, list).await?;
        all.given += added.given;
        all.unmatched += added.unmatched;
    }
    import::remember(&context.postgres, team, id, all).await
}

/// Changes a cohort. `deleted` deletes it and brings it back.
#[utoipa::path(patch, path = "/api/projects/{team_id}/cohorts/{id}",
    operation_id = "updateCohort", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = CohortChange,
    responses((status = 200, body = Cohort), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    request: Request,
) -> Result<Json<Cohort>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let Change(change) = Change::from_request(request, &()).await?;
    Ok(Json(modify(&context, &access, id, change).await?))
}

async fn modify(
    context: &Context,
    access: &TeamAccess,
    id: i64,
    change: CohortChange,
) -> Result<Cohort, ApiError> {
    check_name(change.name.as_deref())?;
    let project = access.team.project_id;
    let query = list_query(context, access, change.query, change.filters_override).await?;
    // Whoever waits for the lock below holds a connection. Many must not take those of others.
    static CHANGES: Semaphore = Semaphore::const_new(4);
    let _turn = CHANGES.acquire().await.map_err(ApiError::internal)?;
    // Needs connections of its own, so it comes before the transaction.
    let target = match matches!(change.filters, Some(Some(_))) || change.deleted == Some(false) {
        true => Some(target_of(context, access).await?),
        false => None,
    };
    let mut transaction = context.postgres.begin().await?;
    // Two changes at the same time could make a circle.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('cohorts:' || $1::text, 0))")
        .bind(project)
        .execute(&mut *transaction)
        .await?;
    let old = one(&mut *transaction, access, id).await?;
    if change
        .is_static
        .is_some_and(|is_static| is_static != old.is_static)
    {
        let detail = "A cohort stays static or dynamic. Make a static copy of it instead.";
        return Err(ApiError::invalid("is_static", detail));
    }
    let deleted = change.deleted.unwrap_or(old.deleted);
    if change.csv.is_some() && (!old.is_static || deleted) {
        let detail = "Persons can only be added to a static cohort.";
        return Err(ApiError::invalid("csv", detail));
    }
    // Whoever changes only the name may send the stored query back.
    let query = query.filter(|query| change.name.is_none() || Some(query) != old.query.as_ref());
    if query.is_some() && (!old.is_static || deleted) {
        let detail = "Persons can only be added to a static cohort.";
        return Err(ApiError::invalid("query", detail));
    }
    let mut known = Known::load_in(&mut transaction, project).await?;
    let filters = change.filters.flatten().map(criteria::clean);
    // Whoever changes only the name may send the filters back.
    let filters = filters.filter(|filters| !old.is_static && *filters != old.filters);
    let name = change.name.as_deref().map_or(&*old.name, str::trim);
    let returns = old.deleted && !deleted && !old.is_static;
    if let Some(target) = target.filter(|_| filters.is_some() || returns) {
        let filters = filters.as_ref().unwrap_or(&old.filters);
        let missing = known.missing(&old.filters);
        check_filters(context, &target, &mut known, id, name, filters, &missing).await?;
        if known.is_behavioural(id) {
            check_flags(&mut transaction, project, &known, id).await?;
        }
    }
    if deleted && !old.deleted {
        let used = usage(&mut transaction, project, id).await?;
        if let Some(reason) = used.why_kept() {
            return Err(ApiError::invalid("deleted", reason));
        }
    }
    sqlx::query(
        "UPDATE cohorts SET name = $3, description = coalesce($4, description),
             filters = coalesce($5, filters), updated_at = now(),
             deleted_at = CASE WHEN $6 THEN coalesce(deleted_at, now()) END
         WHERE project_id = $1 AND id = $2",
    )
    .bind(project)
    .bind(id)
    .bind(name)
    .bind(&change.description)
    .bind(&filters)
    .bind(deleted)
    .execute(&mut *transaction)
    .await?;
    let made = one(&mut *transaction, access, id).await?;
    let what = match (old.deleted, deleted) {
        (false, true) => "deleted",
        (true, false) => "restored",
        _ => "updated",
    };
    log(&mut transaction, access, &made, what).await?;
    if filters.is_some() || old.deleted != deleted {
        calculate_all(context, &mut transaction, project, &known, id).await?;
    }
    if let Some(query) = &query {
        // The calculation comes after it.
        announce(&mut transaction, &[id], &[access.team.id]).await?;
        let job = adding(id, access.team.id, query);
        context.jobs.enqueue_in(&mut transaction, job).await?;
    }
    transaction.commit().await?;
    if let Some(csv) = change.csv {
        add_lists(context, access.team.id, id, vec![csv]).await?;
        calculate_soon(context, access.team.id, &[id]).await?;
    }
    one(&context.postgres, access, id).await
}

/// Flags cannot use a cohort that needs events, also not through another cohort.
async fn check_flags(
    db: &mut PgConnection,
    project: ProjectId,
    known: &Known,
    id: i64,
) -> Result<(), ApiError> {
    for id in [id].into_iter().chain(known.dependents(id)) {
        let flags = usage(db, project, id).await?.feature_flags;
        if let Some(flag) = flags.results.first() {
            let detail = format!(
                "The feature flag '{}' uses this cohort, and flags cannot look at events.",
                flag.name
            );
            return Err(ApiError::invalid("filters", detail));
        }
    }
    Ok(())
}

/// The same as setting `deleted`.
#[utoipa::path(delete, path = "/api/projects/{team_id}/cohorts/{id}",
    operation_id = "deleteCohort", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 204), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let change = CohortChange {
        deleted: Some(true),
        ..CohortChange::default()
    };
    modify(&context, &access, id, change).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct UsedIn {
    id: i64,
    /// Name, or the key of a flag.
    name: String,
    /// Of an insight, for its address.
    short_id: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Uses {
    /// The first 100.
    results: Vec<UsedIn>,
    total: usize,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Usage {
    feature_flags: Uses,
    experiments: Uses,
    insights: Uses,
    cohorts: Uses,
    /// Environments that use it to leave out their own people.
    test_account_filters: Uses,
}

impl Usage {
    pub(crate) fn flag_keys(self) -> impl Iterator<Item = String> {
        self.feature_flags.results.into_iter().map(|used| used.name)
    }

    fn why_kept(&self) -> Option<String> {
        let kinds = [
            ("feature flags", &self.feature_flags),
            ("experiments", &self.experiments),
            ("cohorts", &self.cohorts),
            ("insights", &self.insights),
            ("filters for internal users in", &self.test_account_filters),
        ];
        let used = kinds.into_iter().filter(|(_, uses)| uses.total > 0);
        let used = used.map(|(kind, uses)| {
            let names = uses.results.iter().take(3);
            let names: Vec<_> = names.map(|used| format!("'{}'", used.name)).collect();
            let more = if uses.total > 3 { " and others" } else { "" };
            format!("{kind} {}{more}", names.join(", "))
        });
        let used: Vec<_> = used.collect();
        (!used.is_empty()).then(|| format!("The cohort is used by {}.", used.join("; ")))
    }
}

pub(crate) async fn usage(
    db: &mut PgConnection,
    project: ProjectId,
    id: i64,
) -> Result<Usage, ApiError> {
    // Old filters have the id as text.
    macro_rules! names_it {
        ($column:literal) => {
            concat!(
                "jsonb_path_exists(",
                $column,
                ", '$.** ? (@.type like_regex \"cohort$\" && (@.value == $id || @.value == $text))', ",
                "jsonb_build_object('id', $2::bigint, 'text', $2::text))"
            )
        };
    }
    let mut found = Vec::with_capacity(5);
    for statement in [
        concat!(
            "SELECT f.id, f.key AS name, NULL AS short_id FROM feature_flags f \
             JOIN teams t ON t.id = f.team_id \
             WHERE t.project_id = $1 AND f.deleted_at IS NULL AND ",
            names_it!("f.filters"),
            " ORDER BY f.id"
        ),
        concat!(
            "SELECT e.id, e.name, NULL AS short_id FROM experiments e \
             JOIN teams t ON t.id = e.team_id \
             WHERE t.project_id = $1 AND e.deleted_at IS NULL AND (",
            names_it!("e.metrics"),
            " OR ",
            names_it!("e.metrics_secondary"),
            " OR ",
            names_it!("e.exposure_criteria"),
            ") ORDER BY e.id"
        ),
        concat!(
            "SELECT i.id, i.name, i.short_id FROM insights i JOIN teams t ON t.id = i.team_id \
             WHERE t.project_id = $1 AND i.deleted_at IS NULL AND ",
            names_it!("i.query"),
            " ORDER BY i.id"
        ),
        concat!(
            "SELECT id, name, NULL AS short_id FROM cohorts \
             WHERE project_id = $1 AND deleted_at IS NULL AND NOT is_static AND id <> $2 AND ",
            names_it!("filters"),
            " ORDER BY id"
        ),
        concat!(
            "SELECT id, name, NULL AS short_id FROM teams WHERE project_id = $1 AND ",
            names_it!("test_account_filters"),
            " ORDER BY id"
        ),
    ] {
        let rows = sqlx::query_as::<_, UsedIn>(statement)
            .bind(project)
            .bind(id);
        let mut results = rows.fetch_all(&mut *db).await?;
        let total = results.len();
        results.truncate(100);
        found.push(Uses { results, total });
    }
    let mut found = found.into_iter();
    let mut next = || {
        found.next().unwrap_or(Uses {
            results: vec![],
            total: 0,
        })
    };
    Ok(Usage {
        feature_flags: next(),
        experiments: next(),
        insights: next(),
        cohorts: next(),
        test_account_filters: next(),
    })
}

/// Where the cohort is used.
#[utoipa::path(get, path = "/api/projects/{team_id}/cohorts/{id}/used_in",
    operation_id = "getCohortUsage", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Usage), (status = 404, body = ErrorBody)))]
pub async fn used_in(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<Usage>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    one(&context.postgres, &access, id).await?;
    let mut db = context.postgres.acquire().await.map_err(ApiError::from)?;
    Ok(Json(usage(&mut db, access.team.project_id, id).await?))
}

#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct Calculation {
    id: i64,
    finished_at: DateTime<Utc>,
    duration_ms: i64,
    /// Members it found. Null if it failed.
    count: Option<i64>,
    error_message: Option<String>,
}

/// The last calculations, the newest first. The server keeps 200 of them.
#[utoipa::path(get, path = "/api/projects/{team_id}/cohorts/{id}/calculation_history",
    operation_id = "getCohortHistory", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path), PageFilters),
    responses((status = 200, body = Page<Calculation>), (status = 404, body = ErrorBody)))]
pub async fn history(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    QueryOf(filters): QueryOf<PageFilters>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<Calculation>>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    let page = PageQuery::new(filters.limit, filters.offset)?;
    one(&context.postgres, &access, id).await?;
    let count = sqlx::query_scalar(
        "SELECT count(*) FROM cohort_history WHERE cohort_id = $1 AND team_id = $2",
    );
    let count = count.bind(id).bind(access.team.id);
    let rows = sqlx::query_as(
        "SELECT id, finished_at, duration_ms, member_count AS count, error AS error_message
         FROM cohort_history WHERE cohort_id = $1 AND team_id = $2
         ORDER BY id DESC LIMIT $3 OFFSET $4",
    );
    let rows = rows.bind(id).bind(access.team.id);
    let rows = rows.bind(page.limit).bind(page.offset);
    let (count, rows) = tokio::try_join!(
        count.fetch_one(&context.postgres),
        rows.fetch_all(&context.postgres)
    )?;
    Ok(Json(page.answer(&context, &uri, count, rows)))
}

/// Calculates the cohort again, soon.
#[utoipa::path(post, path = "/api/projects/{team_id}/cohorts/{id}/recalculate",
    operation_id = "recalculateCohort", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Cohort), (status = 404, body = ErrorBody)))]
pub async fn recalculate(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<Cohort>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    if one(&context.postgres, &access, id).await?.deleted {
        return Err(ApiError::NotFound);
    }
    calculate_soon(&context, access.team.id, &[id]).await?;
    Ok(Json(one(&context.postgres, &access, id).await?))
}

/// Makes a static cohort with the members that this one has now.
#[utoipa::path(post, path = "/api/projects/{team_id}/cohorts/{id}/duplicate_as_static_cohort",
    operation_id = "duplicateCohortAsStatic", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 201, body = Cohort), (status = 404, body = ErrorBody)))]
pub async fn duplicate_as_static(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Cohort>), ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let old = one(&context.postgres, &access, id).await?;
    if old.deleted {
        return Err(ApiError::NotFound);
    }
    if !old.is_static && old.version.is_none() {
        let detail = "The cohort has not been calculated yet.";
        return Err(ApiError::Conflict(detail.into()));
    }
    let name: String = old.name.chars().take(380).collect();
    let mut transaction = context.postgres.begin().await?;
    let new: i64 = sqlx::query_scalar(
        "INSERT INTO cohorts (project_id, name, description, is_static, created_by)
         VALUES ($1, $2, $3, true, $4) RETURNING id",
    )
    .bind(access.team.project_id)
    .bind(format!("{name} (static copy)"))
    .bind(&old.description)
    .bind(access.user_id)
    .fetch_one(&mut *transaction)
    .await?;
    let made = one(&mut *transaction, &access, new).await?;
    log(&mut transaction, &access, &made, "created").await?;
    transaction.commit().await?;
    let mut last = Uuid::nil();
    loop {
        let ids = member_ids(&context, &access, &old, last, 0, 50_000).await?;
        let Some(end) = ids.last() else { break };
        last = *end;
        let ids = Ids {
            column: Column::Person,
            ids: ids.iter().map(Uuid::to_string).collect(),
        };
        import::add(&context.postgres, access.team.id, new, ids).await?;
    }
    calculate_soon(&context, access.team.id, &[new]).await?;
    let made = one(&context.postgres, &access, new).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// Members in the order of their ids.
async fn member_ids(
    context: &Context,
    access: &TeamAccess,
    cohort: &Cohort,
    after: Uuid,
    offset: i64,
    limit: i64,
) -> Result<Vec<Uuid>, ApiError> {
    if cohort.is_static {
        // Up to the moment, also before they are copied for queries.
        let ids = sqlx::query_scalar(
            "SELECT person_uuid FROM static_cohort_members
             WHERE cohort_id = $1 AND team_id = $2 AND person_uuid > $3
             ORDER BY person_uuid OFFSET $4 LIMIT $5",
        );
        let ids = ids.bind(cohort.id).bind(access.team.id).bind(after);
        let ids = ids.bind(offset).bind(limit);
        return Ok(ids.fetch_all(&context.postgres).await?);
    }
    #[derive(Deserialize)]
    struct Member {
        person_id: Uuid,
    }
    let rows = context.clickhouse.statement(
        "SELECT DISTINCT person_id FROM cohort_members \
         WHERE team_id = {team:Int64} AND cohort_id = {cohort:Int64} \
             AND version = {version:UInt64} AND person_id > {after:UUID} \
         ORDER BY person_id LIMIT {limit:UInt64} OFFSET {offset:UInt64}",
    );
    let rows = rows
        .param("team", access.team.id)
        .param("cohort", cohort.id)
        .param("version", cohort.version.unwrap_or(0))
        .param("after", after)
        .param("limit", limit)
        .param("offset", offset);
    let rows: Vec<Member> = rows.rows().await.map_err(ApiError::internal)?;
    Ok(rows.into_iter().map(|row| row.person_id).collect())
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageFilters {
    /// At most 1,000; 100 if not given.
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Member {
    /// The uuid of the person.
    id: Uuid,
    uuid: Uuid,
    /// E-mail address, name or user name, or else a distinct id.
    name: String,
    /// Up to 10 of them.
    distinct_ids: Vec<String>,
    #[schema(value_type = Object)]
    properties: Box<RawValue>,
    is_identified: bool,
    created_at: DateTime<Utc>,
}

/// Of the properties of a page, as text. One person can have 640 KB. Those that do not fit
/// are shown without them.
const MAX_PAGE_BYTES: i64 = 8 * 1024 * 1024;

#[derive(sqlx::FromRow)]
struct PersonRow {
    uuid: Uuid,
    /// Read one after the other: small values take many times the memory of their text.
    /// `None`: there is no place for them.
    properties: Option<sqlx::types::Json<Box<RawValue>>>,
    is_identified: bool,
    created_at: DateTime<Utc>,
    distinct_ids: Vec<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MemberFilters {
    /// At most 1,000; 100 if not given.
    limit: Option<i64>,
    offset: Option<i64>,
    /// Which of these persons are in the static cohort: their uuids with commas, at most 1,000.
    /// Nothing else is looked at then.
    person_ids: Option<String>,
}

/// Those of the persons that are in the static cohort.
async fn among(
    context: &Context,
    access: &TeamAccess,
    cohort: &Cohort,
    persons: &str,
) -> Result<Vec<Uuid>, ApiError> {
    let wrong = |detail| ApiError::invalid("person_ids", detail);
    if !cohort.is_static {
        return Err(wrong("Only a static cohort can be asked for some persons."));
    }
    let persons = persons.split(',').map(str::trim);
    let persons = persons.filter(|id| !id.is_empty()).map(str::parse);
    let persons: Result<Vec<Uuid>, _> = persons.collect();
    let persons = persons.map_err(|_| wrong("Give uuids with commas."))?;
    if persons.len() > MAX_PERSONS {
        return Err(wrong("Ask for at most 1,000 persons at once."));
    }
    let found = sqlx::query_scalar(
        "SELECT person_uuid FROM static_cohort_members
         WHERE cohort_id = $1 AND team_id = $2 AND person_uuid = ANY($3) ORDER BY person_uuid",
    );
    let found = found.bind(cohort.id).bind(access.team.id).bind(persons);
    Ok(found.fetch_all(&context.postgres).await?)
}

/// The members. Those who were merged or deleted since the calculation are left out, so a
/// page can be shorter than `limit`; `next` says whether there are more.
#[utoipa::path(get, path = "/api/projects/{team_id}/cohorts/{id}/persons",
    operation_id = "listCohortPersons", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path), MemberFilters),
    responses((status = 200, body = Page<Member>), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn persons(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    QueryOf(filters): QueryOf<MemberFilters>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<Member>>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    context
        .auth
        .team(&headers, access.team.id, Scope::read("person"))
        .await?;
    let cohort = one(&context.postgres, &access, id).await?;
    if cohort.deleted {
        return Err(ApiError::NotFound);
    }
    let chosen = match &filters.person_ids {
        Some(persons) => Some(among(&context, &access, &cohort, persons).await?),
        None => None,
    };
    let page = match &chosen {
        Some(_) => PageQuery::new(Some(MAX_PERSONS as i64), None)?,
        None => PageQuery::new(filters.limit, filters.offset)?,
    };
    let count = match (cohort.is_static, &chosen) {
        (_, Some(chosen)) => chosen.len() as i64,
        (true, None) => {
            let count = sqlx::query_scalar(
                "SELECT count(*) FROM static_cohort_members WHERE cohort_id = $1 AND team_id = $2",
            );
            let count = count.bind(id).bind(access.team.id);
            count.fetch_one(&context.postgres).await?
        }
        (false, None) => cohort.count.unwrap_or(0),
    };
    let ids = match chosen {
        Some(chosen) => chosen,
        None => {
            let (offset, limit) = (page.offset, page.limit);
            member_ids(&context, &access, &cohort, Uuid::nil(), offset, limit).await?
        }
    };
    let rows: Vec<PersonRow> = sqlx::query_as(
        "SELECT uuid, CASE WHEN sum(octet_length(properties::text)) OVER (ORDER BY uuid) <= $3
                 THEN properties END AS properties, is_identified, created_at, ARRAY(
             SELECT distinct_id FROM person_distinct_ids d
             WHERE d.team_id = $1 AND d.person_id = persons.id LIMIT 10) AS distinct_ids
         FROM persons WHERE team_id = $1 AND uuid = ANY($2) ORDER BY uuid",
    )
    .bind(access.team.id)
    .bind(ids)
    .bind(MAX_PAGE_BYTES)
    .fetch_all(&context.postgres)
    .await?;
    let names = access.team.person_names();
    let rows = rows.into_iter().map(|row| {
        let properties = match row.properties {
            Some(sqlx::types::Json(text)) => read_properties(&text),
            None => Map::from_iter([("$too_large_to_show".to_owned(), true.into())]),
        };
        let name = name_of(&names, &properties);
        let name = name.or_else(|| row.distinct_ids.first().cloned());
        Member {
            id: row.uuid,
            uuid: row.uuid,
            name: name.unwrap_or_else(|| row.uuid.to_string()),
            distinct_ids: row.distinct_ids,
            properties: to_raw_value(&properties).unwrap_or_default(),
            is_identified: row.is_identified,
            created_at: row.created_at,
        }
    });
    Ok(Json(page.answer(&context, &uri, count, rows.collect())))
}

/// A static cohort that is not deleted.
async fn static_one(context: &Context, access: &TeamAccess, id: i64) -> Result<Cohort, ApiError> {
    let cohort = one(&context.postgres, access, id).await?;
    match (cohort.deleted, cohort.is_static) {
        (true, _) => Err(ApiError::NotFound),
        (_, false) => {
            let detail = "Only the members of a static cohort can be chosen.";
            Err(ApiError::invalid("id", detail))
        }
        _ => Ok(cohort),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AddPersons {
    /// Uuids of persons, at most 1,000.
    person_ids: Vec<Uuid>,
}

/// Adds persons to a static cohort.
#[utoipa::path(patch,
    path = "/api/projects/{team_id}/cohorts/{id}/add_persons_to_static_cohort",
    operation_id = "addPersonsToCohort", tag = TAG, request_body = AddPersons,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Cohort), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn add_persons(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(request): Input<AddPersons>,
) -> Result<Json<Cohort>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let cohort = static_one(&context, &access, id).await?;
    if !(1..=MAX_PERSONS).contains(&request.person_ids.len()) {
        let detail = "Send 1 to 1,000 persons at once.";
        return Err(ApiError::invalid("person_ids", detail));
    }
    let ids = Ids {
        column: Column::Person,
        ids: request.person_ids.iter().map(Uuid::to_string).collect(),
    };
    add_lists(&context, access.team.id, id, vec![ids]).await?;
    let mut db = context.postgres.acquire().await.map_err(ApiError::from)?;
    log(&mut db, &access, &cohort, "persons_added").await?;
    drop(db);
    calculate_soon(&context, access.team.id, &[id]).await?;
    Ok(Json(one(&context.postgres, &access, id).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RemovePerson {
    /// The uuid of the person.
    person_id: Uuid,
}

/// Removes a person from a static cohort.
#[utoipa::path(patch,
    path = "/api/projects/{team_id}/cohorts/{id}/remove_person_from_static_cohort",
    operation_id = "removePersonFromCohort", tag = TAG, request_body = RemovePerson,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Cohort), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn remove_person(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(request): Input<RemovePerson>,
) -> Result<Json<Cohort>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let cohort = static_one(&context, &access, id).await?;
    let mut transaction = context.postgres.begin().await?;
    let removed = sqlx::query(
        "DELETE FROM static_cohort_members
         WHERE cohort_id = $1 AND team_id = $2 AND person_uuid = $3",
    )
    .bind(id)
    .bind(access.team.id)
    .bind(request.person_id)
    .execute(&mut *transaction)
    .await?;
    if removed.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    log(&mut transaction, &access, &cohort, "person_removed").await?;
    transaction.commit().await?;
    calculate_soon(&context, access.team.id, &[id]).await?;
    Ok(Json(one(&context.postgres, &access, id).await?))
}
