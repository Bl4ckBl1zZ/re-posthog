//! The API for batch exports.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::with_slash;
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use crate::export::{self, COLUMNS, Credentials, Export, floor, length};
use crate::http::{check_name, log, path, query, read};

const SCOPE: &str = "batch_export";
const TAG: &str = "batch_exports";
const MOST: i64 = 50;
/// Of one request to export older events.
const MOST_RUNS: i64 = 1000;

pub fn routes() -> OpenApiRouter<Context> {
    let endpoints = [
        routes!(list, create),
        routes!(test),
        routes!(get, update, delete),
        routes!(runs, backfill),
    ];
    endpoints.into_iter().fold(OpenApiRouter::new(), with_slash)
}

type Body = Result<Json<Value>, JsonRejection>;

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
struct ExportRun {
    id: i64,
    /// The events received from here on, until `data_to`.
    data_from: DateTime<Utc>,
    data_to: DateTime<Utc>,
    /// `waiting`, `running`, `done` or `failed`.
    status: String,
    attempts: i32,
    rows: Option<i64>,
    bytes: Option<i64>,
    file: Option<String>,
    error: Option<String>,
    created_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
}

const RUN_COLUMNS: &str = "id, data_from, data_to, status, attempts, rows, bytes, file, error, \
    created_at, finished_at";

/// The access key is never shown.
#[derive(Debug, Serialize, ToSchema)]
struct ExportView {
    id: Uuid,
    name: String,
    /// `hour` or `day`, in UTC.
    interval: String,
    /// `parquet`, or `jsonl` for JSON lines with gzip.
    format: String,
    bucket: String,
    region: String,
    endpoint: Option<String>,
    prefix: String,
    include_events: Vec<String>,
    exclude_events: Vec<String>,
    enabled: bool,
    disabled_reason: Option<String>,
    /// Why one that was moved from PostHog is off, and what to check.
    moved_note: Option<String>,
    /// It was moved without its access key, so somebody has to enter one.
    needs_key: bool,
    exported_until: DateTime<Utc>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    last_run: Option<ExportRun>,
}

fn view(row: Export, last_run: Option<ExportRun>) -> ExportView {
    ExportView {
        id: row.id,
        name: row.name,
        interval: row.interval,
        format: row.format,
        bucket: row.bucket,
        region: row.region,
        endpoint: row.endpoint,
        prefix: row.prefix,
        include_events: row.include_events,
        exclude_events: row.exclude_events,
        enabled: row.enabled,
        disabled_reason: row.disabled_reason,
        moved_note: row.moved_note,
        needs_key: row.credentials.is_empty(),
        exported_until: row.exported_until,
        created_at: row.created_at,
        updated_at: row.updated_at,
        last_run,
    }
}

async fn last_run(context: &Context, export: Uuid) -> Result<Option<ExportRun>, ApiError> {
    let sql = format!(
        "SELECT {RUN_COLUMNS} FROM batch_export_runs WHERE export_id = $1
         ORDER BY data_from DESC, id DESC LIMIT 1"
    );
    let run = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(export);
    Ok(run.fetch_optional(&context.postgres).await?)
}

async fn find(db: impl sqlx::PgExecutor<'_>, team: TeamId, id: Uuid) -> Result<Export, ApiError> {
    let sql = format!(
        "SELECT {COLUMNS} FROM batch_exports WHERE id = $1 AND team_id = $2 AND deleted_at IS NULL"
    );
    let row = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(id).bind(team);
    Ok(row.fetch_one(db).await?)
}

#[utoipa::path(get, path = "/api/projects/{team_id}/batch_exports",
    operation_id = "listBatchExports", tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Vec<ExportView>), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn list(
    State(context): State<Context>,
    headers: HeaderMap,
    team: Result<Path<TeamId>, PathRejection>,
) -> Result<Json<Vec<ExportView>>, ApiError> {
    let team = path(team)?;
    context
        .auth
        .team(&headers, team, Scope::read(SCOPE))
        .await?;
    let sql = format!(
        "SELECT {COLUMNS} FROM batch_exports WHERE team_id = $1 AND deleted_at IS NULL
         ORDER BY lower(name), id"
    );
    let rows: Vec<Export> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(team)
        .fetch_all(&context.postgres)
        .await?;
    let mut views = vec![];
    for row in rows {
        let last = last_run(&context, row.id).await?;
        views.push(view(row, last));
    }
    Ok(Json(views))
}

#[utoipa::path(get, path = "/api/projects/{team_id}/batch_exports/{id}",
    operation_id = "getBatchExport", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = ExportView), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn get(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
) -> Result<Json<ExportView>, ApiError> {
    let (team, id) = path(ids)?;
    context
        .auth
        .team(&headers, team, Scope::read(SCOPE))
        .await?;
    let row = find(&context.postgres, team, id).await?;
    let last = last_run(&context, id).await?;
    Ok(Json(view(row, last)))
}

/// For a new export everything but the lists, the endpoint and the prefix is needed. For
/// a change, what is absent stays as it is.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
struct ExportInput {
    name: Option<String>,
    interval: Option<String>,
    format: Option<String>,
    bucket: Option<String>,
    region: Option<String>,
    /// For stores other than AWS. Empty: AWS.
    endpoint: Option<String>,
    /// Folder in the bucket.
    prefix: Option<String>,
    /// Both parts are needed, or none. They have to be entered again if the endpoint or
    /// the bucket changes.
    access_key_id: Option<String>,
    secret_access_key: Option<String>,
    /// Empty: all.
    include_events: Option<Vec<String>>,
    exclude_events: Option<Vec<String>>,
    enabled: Option<bool>,
}

fn is_word(text: &str, others: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || others.contains(c);
    !text.is_empty() && text.chars().all(allowed)
}

/// Puts the input over what is stored.
fn apply(
    context: &Context,
    mut export: Export,
    input: ExportInput,
) -> Result<(Export, Option<Credentials>), ApiError> {
    let required = |attr: &str| ApiError::invalid(attr, "This field is required.");
    let place = (export.endpoint.clone(), export.bucket.clone());
    if let Some(name) = input.name {
        export.name = check_name(&name)?;
    }
    for (attr, new, value, choices) in [
        (
            "interval",
            input.interval,
            &mut export.interval,
            ["hour", "day"],
        ),
        (
            "format",
            input.format,
            &mut export.format,
            ["parquet", "jsonl"],
        ),
    ] {
        if let Some(new) = new {
            *value = new;
        }
        if !choices.contains(&value.as_str()) {
            let detail = format!("Must be {} or {}.", choices[0], choices[1]);
            return Err(ApiError::invalid(attr, detail));
        }
    }
    if let Some(bucket) = input.bucket {
        export.bucket = bucket.trim().to_owned();
    }
    if export.bucket.is_empty() {
        return Err(required("bucket"));
    }
    if export.bucket.len() > 255 || !is_word(&export.bucket, ".-_") {
        return Err(ApiError::invalid(
            "bucket",
            "This is not the name of a bucket.",
        ));
    }
    if let Some(region) = input.region {
        export.region = region.trim().to_owned();
    }
    if export.region.len() > 100 || !is_word(&export.region, "-_") {
        return Err(ApiError::invalid(
            "region",
            "This is not the name of a region.",
        ));
    }
    if let Some(endpoint) = input.endpoint {
        let endpoint = endpoint.trim().trim_end_matches('/').to_owned();
        if !endpoint.is_empty() {
            let checked = context.config.network().check(&endpoint);
            checked.map_err(|detail| ApiError::invalid("endpoint", detail))?;
        }
        export.endpoint = Some(endpoint).filter(|endpoint| !endpoint.is_empty());
    }
    if let Some(prefix) = input.prefix {
        let prefix = prefix.trim().trim_matches('/').to_owned();
        let part = |part: &str| ![".", ".."].contains(&part) && is_word(part, "._-=");
        if prefix.len() > 500 || !(prefix.is_empty() || prefix.split('/').all(part)) {
            let detail = "Only letters, digits, `.`, `_`, `-`, `=` and `/` between folders.";
            return Err(ApiError::invalid("prefix", detail));
        }
        export.prefix = prefix;
    }
    for (attr, new, value) in [
        (
            "include_events",
            input.include_events,
            &mut export.include_events,
        ),
        (
            "exclude_events",
            input.exclude_events,
            &mut export.exclude_events,
        ),
    ] {
        if let Some(new) = new {
            // They have to fit in the address of a query.
            if new.len() > 200 || new.iter().map(String::len).sum::<usize>() > 10_000 {
                return Err(ApiError::invalid(attr, "At most 200 events."));
            }
            *value = new;
        }
    }
    if let Some(enabled) = input.enabled {
        export.enabled = enabled;
        export.disabled_reason = None;
        if enabled {
            export.moved_note = None;
        }
    }
    let given = |text: Option<String>| text.filter(|text| !text.trim().is_empty());
    let credentials = match (given(input.access_key_id), given(input.secret_access_key)) {
        (Some(id), Some(secret)) => Some(Credentials {
            access_key_id: id.trim().to_owned(),
            secret_access_key: secret.trim().to_owned(),
        }),
        (None, None) => None,
        (None, _) => return Err(required("access_key_id")),
        (_, None) => return Err(required("secret_access_key")),
    };
    if credentials.is_none() {
        if export.credentials.is_empty() {
            return Err(required("access_key_id"));
        }
        if place != (export.endpoint.clone(), export.bucket.clone()) {
            let detail = "Enter the access key again, because the bucket or its address changed.";
            return Err(ApiError::invalid("access_key_id", detail));
        }
    }
    Ok((export, credentials))
}

fn blank(team: TeamId) -> Export {
    let now = Utc::now();
    Export {
        id: Uuid::new_v4(),
        team_id: team,
        name: String::new(),
        interval: String::new(),
        format: String::new(),
        bucket: String::new(),
        region: "us-east-1".into(),
        endpoint: None,
        prefix: String::new(),
        credentials: String::new(),
        include_events: vec![],
        exclude_events: vec![],
        enabled: true,
        disabled_reason: None,
        moved_note: None,
        exported_until: now,
        created_at: now,
        updated_at: now,
    }
}

/// The first file is that of the hour or day which has just begun.
#[utoipa::path(post, path = "/api/projects/{team_id}/batch_exports",
    operation_id = "createBatchExport", tag = TAG, params(("team_id" = i64, Path)),
    request_body = ExportInput,
    responses((status = 201, body = ExportView), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn create(
    State(context): State<Context>,
    headers: HeaderMap,
    team: Result<Path<TeamId>, PathRejection>,
    body: Body,
) -> Result<(StatusCode, Json<ExportView>), ApiError> {
    let team = path(team)?;
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let input: ExportInput = read(body)?;
    if input.name.is_none() {
        return Err(ApiError::invalid("name", "This field is required."));
    }
    let (export, credentials) = apply(&context, blank(team), input)?;
    let id = export.id;
    let sealed = match credentials {
        Some(credentials) => credentials.seal(&context.secrets, id)?,
        None => {
            return Err(ApiError::invalid(
                "access_key_id",
                "This field is required.",
            ));
        }
    };
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM batch_exports WHERE team_id = $1 AND deleted_at IS NULL",
    )
    .bind(team)
    .fetch_one(&context.postgres)
    .await?;
    if count >= MOST {
        let detail = format!("A project can have {MOST} exports.");
        return Err(ApiError::invalid("name", detail));
    }
    let mut transaction = context.postgres.begin().await?;
    sqlx::query(
        "INSERT INTO batch_exports (id, team_id, name, interval, format, bucket, region, endpoint,
             prefix, credentials, include_events, exclude_events, enabled, exported_until,
             created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(id)
    .bind(team)
    .bind(export.name)
    .bind(&export.interval)
    .bind(export.format)
    .bind(export.bucket)
    .bind(export.region)
    .bind(export.endpoint)
    .bind(export.prefix)
    .bind(sealed)
    .bind(export.include_events)
    .bind(export.exclude_events)
    .bind(export.enabled)
    .bind(floor(Utc::now(), &export.interval))
    .bind(access.user_id)
    .execute(&mut *transaction)
    .await?;
    log(
        &mut transaction,
        &access,
        "BatchExport",
        id,
        "created",
        json!({}),
    )
    .await?;
    transaction.commit().await?;
    let row = find(&context.postgres, team, id).await?;
    Ok((StatusCode::CREATED, Json(view(row, None))))
}

/// An export that is switched on again also makes the files that are missing.
#[utoipa::path(patch, path = "/api/projects/{team_id}/batch_exports/{id}",
    operation_id = "updateBatchExport", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = ExportInput,
    responses((status = 200, body = ExportView), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn update(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
    body: Body,
) -> Result<Json<ExportView>, ApiError> {
    let (team, id) = path(ids)?;
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let input: ExportInput = read(body)?;
    let mut transaction = context.postgres.begin().await?;
    sqlx::query("SELECT FROM batch_exports WHERE id = $1 AND team_id = $2 FOR UPDATE")
        .bind(id)
        .bind(team)
        .execute(&mut *transaction)
        .await?;
    let old = find(&mut *transaction, team, id).await?;
    let (mut export, credentials) = apply(&context, old.clone(), input)?;
    if let Some(credentials) = credentials {
        export.credentials = credentials.seal(&context.secrets, id)?;
    }
    if export.interval != old.interval {
        // Some hours may be in two files, but none is missing.
        export.exported_until = floor(old.exported_until, &export.interval);
    }
    sqlx::query(
        "UPDATE batch_exports SET name = $2, interval = $3, format = $4, bucket = $5, region = $6,
             endpoint = $7, prefix = $8, credentials = $9, include_events = $10,
             exclude_events = $11, enabled = $12, disabled_reason = $13, exported_until = $14,
             moved_note = $15, updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(export.name)
    .bind(export.interval)
    .bind(export.format)
    .bind(export.bucket)
    .bind(export.region)
    .bind(export.endpoint)
    .bind(export.prefix)
    .bind(export.credentials)
    .bind(export.include_events)
    .bind(export.exclude_events)
    .bind(export.enabled)
    .bind(export.disabled_reason)
    .bind(export.exported_until)
    .bind(export.moved_note)
    .execute(&mut *transaction)
    .await?;
    log(
        &mut transaction,
        &access,
        "BatchExport",
        id,
        "updated",
        json!({}),
    )
    .await?;
    transaction.commit().await?;
    let row = find(&context.postgres, team, id).await?;
    let last = last_run(&context, id).await?;
    Ok(Json(view(row, last)))
}

/// Files that were written stay.
#[utoipa::path(delete, path = "/api/projects/{team_id}/batch_exports/{id}",
    operation_id = "deleteBatchExport", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn delete(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    let (team, id) = path(ids)?;
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let mut transaction = context.postgres.begin().await?;
    let deleted = sqlx::query(
        "UPDATE batch_exports SET deleted_at = now(), enabled = false, credentials = ''
         WHERE id = $1 AND team_id = $2 AND deleted_at IS NULL",
    )
    .bind(id)
    .bind(team)
    .execute(&mut *transaction)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    log(
        &mut transaction,
        &access,
        "BatchExport",
        id,
        "deleted",
        json!({}),
    )
    .await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
struct ExportTest {
    /// A saved one, whose access key is used if none is given.
    id: Option<Uuid>,
    #[serde(flatten)]
    input: ExportInput,
}

#[derive(Debug, Serialize, ToSchema)]
struct ExportTestResult {
    ok: bool,
    error: Option<String>,
}

/// Writes a small file to the bucket and deletes it, without saving anything.
#[utoipa::path(post, path = "/api/projects/{team_id}/batch_exports/test",
    operation_id = "testBatchExport", tag = TAG, params(("team_id" = i64, Path)),
    request_body = ExportTest,
    responses((status = 200, body = ExportTestResult), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn test(
    State(context): State<Context>,
    headers: HeaderMap,
    team: Result<Path<TeamId>, PathRejection>,
    body: Body,
) -> Result<Json<ExportTestResult>, ApiError> {
    let team = path(team)?;
    context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let input: ExportTest = read(body)?;
    let old = match input.id {
        Some(id) => find(&context.postgres, team, id).await?,
        None => blank(team),
    };
    let (export, credentials) = apply(&context, old, input.input)?;
    let credentials = match credentials {
        Some(credentials) => Ok(credentials),
        None => Credentials::open(&context.secrets, &export),
    };
    let result = match credentials {
        Ok(credentials) => export::check(&context, &export, &credentials).await,
        Err(error) => Err(error),
    };
    Ok(Json(ExportTestResult {
        ok: result.is_ok(),
        error: result.err(),
    }))
}

#[derive(Debug, Serialize, ToSchema)]
struct ExportRunPage {
    results: Vec<ExportRun>,
    /// Pass as `offset` for the next page.
    next: Option<i64>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct RunQuery {
    offset: Option<i64>,
}

/// The newest hours or days first.
#[utoipa::path(get, path = "/api/projects/{team_id}/batch_exports/{id}/runs",
    operation_id = "listBatchExportRuns", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), RunQuery),
    responses((status = 200, body = ExportRunPage), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn runs(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
    page: Result<Query<RunQuery>, QueryRejection>,
) -> Result<Json<ExportRunPage>, ApiError> {
    const PAGE: i64 = 100;
    let (team, id) = path(ids)?;
    context
        .auth
        .team(&headers, team, Scope::read(SCOPE))
        .await?;
    find(&context.postgres, team, id).await?;
    let offset = query(page)?.offset.unwrap_or(0).max(0);
    let sql = format!(
        "SELECT {RUN_COLUMNS} FROM batch_export_runs WHERE export_id = $1
         ORDER BY data_from DESC, id DESC LIMIT $2 OFFSET $3"
    );
    let results: Vec<ExportRun> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .bind(PAGE)
        .bind(offset)
        .fetch_all(&context.postgres)
        .await?;
    let next = (results.len() as i64 == PAGE).then_some(offset + PAGE);
    Ok(Json(ExportRunPage { results, next }))
}

#[derive(Debug, Deserialize, ToSchema)]
struct Backfill {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
struct BackfillStarted {
    runs: i64,
}

/// Writes the files of a past time, also those that exist already.
#[utoipa::path(post, path = "/api/projects/{team_id}/batch_exports/{id}/runs",
    operation_id = "backfillBatchExport", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = Backfill,
    responses((status = 200, body = BackfillStarted), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn backfill(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
    body: Body,
) -> Result<Json<BackfillStarted>, ApiError> {
    let (team, id) = path(ids)?;
    context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let input: Backfill = read(body)?;
    let export = find(&context.postgres, team, id).await?;
    let length = length(&export.interval);
    let mut from = floor(input.from, &export.interval);
    // The current hour or day is not over.
    let end = input.to.min(floor(Utc::now(), &export.interval));
    if from >= end {
        let detail = "There is no whole hour or day in this time that is over.";
        return Err(ApiError::invalid("from", detail));
    }
    if (end - from).num_seconds() / length.num_seconds() >= MOST_RUNS {
        let detail = format!("At most {MOST_RUNS} files at once.");
        return Err(ApiError::invalid("from", detail));
    }
    let mut transaction = context.postgres.begin().await?;
    let mut runs = 0;
    while from < end {
        export::add_run(&context, &mut transaction, id, from, from + length).await?;
        from += length;
        runs += 1;
    }
    transaction.commit().await?;
    Ok(Json(BackfillStarted { runs }))
}
