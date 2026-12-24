//! The API for batch exports.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::with_slash;
use app_core::ids::TeamId;
use app_core::teams::Team;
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

use crate::export::{self, COLUMNS, Chosen, Credentials, Export, compressions};
use crate::http::{DayCount, MetricQuery, check_name, log, path, query, read, times, week, zone};

const SCOPE: &str = "batch_export";
const TAG: &str = "batch_exports";
const MOST: i64 = 50;
/// Of one request to export older events.
const MOST_RUNS: usize = 1000;

pub fn routes() -> OpenApiRouter<Context> {
    let endpoints = [
        routes!(list, create),
        routes!(test),
        routes!(get, update, delete),
        routes!(restore),
        routes!(metrics),
        routes!(runs, backfill),
        routes!(retry_run),
        routes!(cancel_run),
        routes!(backfills),
        routes!(cancel_backfill),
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
    /// `waiting`, `running`, `done`, `failed` or `cancelled`.
    status: String,
    attempts: i32,
    rows: Option<i64>,
    bytes: Option<i64>,
    file: Option<String>,
    error: Option<String>,
    created_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
    backfill_id: Option<i64>,
}

const RUN_COLUMNS: &str = "id, data_from, data_to, status, attempts, rows, bytes, file, error, \
    created_at, finished_at, backfill_id";

/// The access key is never shown.
#[derive(Debug, Serialize, ToSchema)]
struct ExportView {
    id: Uuid,
    name: String,
    /// `hour`, `day` or `week`.
    interval: String,
    /// When a day or a week begins: the zone, the hour, and the day from 0, Sunday.
    timezone: String,
    start_hour: i16,
    start_day: i16,
    ends_at: Option<DateTime<Utc>>,
    /// `parquet`, or `jsonl` for JSON lines.
    format: String,
    /// Null: zstd for Parquet, gzip for JSON lines.
    compression: Option<String>,
    encryption: Option<String>,
    kms_key_id: Option<String>,
    bucket: String,
    region: String,
    endpoint: Option<String>,
    prefix: String,
    include_events: Vec<String>,
    exclude_events: Vec<String>,
    /// Property filters, as a list.
    #[schema(value_type = Vec<Object>)]
    filters: Value,
    enabled: bool,
    disabled_reason: Option<String>,
    /// Why one that was moved from PostHog is off, and what to check.
    moved_note: Option<String>,
    /// It was moved without its access key, so somebody has to enter one.
    needs_key: bool,
    exported_until: DateTime<Utc>,
    /// `id`, `first_name` and `email`.
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    last_run: Option<ExportRun>,
    /// Files that were written, only in the list, where each row has a small chart.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    last_week: Vec<DayCount>,
}

fn view(row: Export, last_run: Option<ExportRun>) -> ExportView {
    ExportView {
        id: row.id,
        name: row.name,
        interval: row.interval,
        timezone: row.timezone,
        start_hour: row.start_hour,
        start_day: row.start_day,
        ends_at: row.ends_at,
        format: row.format,
        compression: row.compression,
        encryption: row.encryption,
        kms_key_id: row.kms_key_id,
        bucket: row.bucket,
        region: row.region,
        endpoint: row.endpoint,
        prefix: row.prefix,
        include_events: row.include_events,
        exclude_events: row.exclude_events,
        filters: row.filters,
        enabled: row.enabled,
        disabled_reason: row.disabled_reason,
        moved_note: row.moved_note,
        needs_key: row.credentials.is_empty(),
        exported_until: row.exported_until,
        created_by: row.created_by,
        created_at: row.created_at,
        updated_at: row.updated_at,
        last_run,
        last_week: vec![],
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
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let days: Vec<(Uuid, chrono::NaiveDate, i64, i64)> = sqlx::query_as(
        "SELECT export_id, (finished_at AT TIME ZONE 'UTC')::date,
             count(*) FILTER (WHERE status = 'done'), count(*) FILTER (WHERE status = 'failed')
         FROM batch_export_runs
         WHERE export_id = ANY($1) AND finished_at > now() - interval '7 days' GROUP BY 1, 2",
    )
    .bind(&ids)
    .fetch_all(&context.postgres)
    .await?;
    let mut views = vec![];
    for row in rows {
        let last = last_run(&context, row.id).await?;
        let own = days.iter().filter(|(id, ..)| *id == row.id);
        let own: Vec<_> = own
            .map(|(_, day, done, failed)| (*day, *done, *failed))
            .collect();
        let mut view = view(row, last);
        view.last_week = week(&own);
        views.push(view);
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
    /// Such as `Europe/Berlin`. For days and weeks.
    timezone: Option<String>,
    /// 0 to 23.
    start_hour: Option<i16>,
    /// 0 to 6, from Sunday on. For weeks.
    start_day: Option<i16>,
    /// The export ends with the file that has this time. Null: it goes on.
    #[serde(deserialize_with = "given_time")]
    #[schema(value_type = Option<DateTime<Utc>>)]
    ends_at: Option<Option<DateTime<Utc>>>,
    format: Option<String>,
    /// For Parquet zstd, snappy, gzip, lz4, brotli or none, for JSON lines gzip or none.
    /// Empty: the first of these.
    compression: Option<String>,
    /// `AES256` or `aws:kms`. Empty: as the bucket does it.
    encryption: Option<String>,
    /// Needed for `aws:kms`.
    kms_key_id: Option<String>,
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
    /// Property filters as in insights. An event has to fit all of them.
    #[schema(value_type = Option<Vec<Object>>)]
    filters: Option<Vec<Value>>,
    enabled: Option<bool>,
}

/// So that null is not the same as nothing.
#[allow(clippy::option_option)]
fn given_time<'de, D: serde::Deserializer<'de>>(
    value: D,
) -> Result<Option<Option<DateTime<Utc>>>, D::Error> {
    Option::deserialize(value).map(Some)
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
            &["hour", "day", "week"][..],
        ),
        (
            "format",
            input.format,
            &mut export.format,
            &["parquet", "jsonl"][..],
        ),
    ] {
        if let Some(new) = new {
            *value = new;
        }
        if !choices.contains(&value.as_str()) {
            let detail = format!("Must be one of {}.", choices.join(", "));
            return Err(ApiError::invalid(attr, detail));
        }
    }
    if let Some(zone) = input.timezone {
        if zone.parse::<chrono_tz::Tz>().is_err() {
            return Err(ApiError::invalid("timezone", "There is no such time zone."));
        }
        export.timezone = zone;
    }
    for (attr, new, value, most) in [
        ("start_hour", input.start_hour, &mut export.start_hour, 23),
        ("start_day", input.start_day, &mut export.start_day, 6),
    ] {
        if let Some(new) = new {
            if !(0..=most).contains(&new) {
                let detail = format!("Must be from 0 to {most}.");
                return Err(ApiError::invalid(attr, detail));
            }
            *value = new;
        }
    }
    if let Some(end) = input.ends_at {
        export.ends_at = end;
    }
    let filled = |text: String| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
    if let Some(compression) = input.compression {
        export.compression = filled(compression);
    }
    let known = compressions(&export.format);
    if let Some(compression) = &export.compression
        && !known.contains(&compression.as_str())
    {
        let detail = format!("Must be one of {}.", known.join(", "));
        return Err(ApiError::invalid("compression", detail));
    }
    if let Some(encryption) = input.encryption {
        export.encryption = filled(encryption);
    }
    if let Some(key) = input.kms_key_id {
        export.kms_key_id = filled(key);
    }
    match export.encryption.as_deref() {
        None | Some("AES256") => export.kms_key_id = None,
        Some("aws:kms") => {
            let id = export.kms_key_id.as_deref().unwrap_or_default();
            if id.is_empty() {
                return Err(required("kms_key_id"));
            }
            if id.len() > 500 || !is_word(id, "-_/:") {
                let detail = "This is not the id or the ARN of a key.";
                return Err(ApiError::invalid("kms_key_id", detail));
            }
        }
        _ => {
            return Err(ApiError::invalid(
                "encryption",
                "Must be AES256 or aws:kms.",
            ));
        }
    }
    if let Some(filters) = input.filters {
        let filters = Value::from(filters);
        if filters.to_string().len() > 50_000 {
            return Err(ApiError::invalid("filters", "They are longer than 50 KB."));
        }
        export.filters = filters;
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
        timezone: "UTC".into(),
        start_hour: 0,
        start_day: 0,
        ends_at: None,
        format: String::new(),
        compression: None,
        encryption: None,
        kms_key_id: None,
        bucket: String::new(),
        region: "us-east-1".into(),
        endpoint: None,
        prefix: String::new(),
        credentials: String::new(),
        include_events: vec![],
        exclude_events: vec![],
        filters: json!([]),
        enabled: true,
        disabled_reason: None,
        moved_note: None,
        exported_until: now,
        created_by: None,
        created_at: now,
        updated_at: now,
    }
}

/// Whether its property filters can be used. A time without length is enough to see it.
async fn check_filters(
    context: &Context,
    team: &std::sync::Arc<Team>,
    export: &Export,
) -> Result<(), ApiError> {
    let now = Utc::now();
    let chosen = Chosen::new(context, team.clone(), &export.filters, (now, now));
    chosen.await.map(|_| ())
}

async fn has_room(context: &Context, team: TeamId) -> Result<(), ApiError> {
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
    Ok(())
}

/// The first file is that of the hour, day or week which has just begun.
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
    check_filters(&context, &access.team, &export).await?;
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
    has_room(&context, team).await?;
    let first = export.floor(Utc::now());
    let mut transaction = context.postgres.begin().await?;
    sqlx::query(
        "INSERT INTO batch_exports (id, team_id, name, interval, format, bucket, region, endpoint,
             prefix, credentials, include_events, exclude_events, enabled, exported_until,
             created_by, timezone, start_hour, start_day, ends_at, compression, encryption,
             kms_key_id, filters)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18,
             $19, $20, $21, $22, $23)",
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
    .bind(first)
    .bind(access.user_id)
    .bind(export.timezone)
    .bind(export.start_hour)
    .bind(export.start_day)
    .bind(export.ends_at)
    .bind(export.compression)
    .bind(export.encryption)
    .bind(export.kms_key_id)
    .bind(export.filters)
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
    // Before the transaction, because it needs connections of its own.
    let mut checked = None;
    if input.filters.is_some() {
        let old = find(&context.postgres, team, id).await?;
        let mut new = old.clone();
        new.filters = Value::from(input.filters.clone().unwrap_or_default());
        if new.filters != old.filters {
            check_filters(&context, &access.team, &new).await?;
            checked = Some(new.filters);
        }
    }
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
    if export.filters != old.filters && checked.as_ref() != Some(&export.filters) {
        let detail = "The filters were just changed by somebody else. Try again.";
        return Err(ApiError::Conflict(detail.into()));
    }
    let time = |export: &Export| {
        let Export {
            interval, timezone, ..
        } = export;
        let start = (export.start_hour, export.start_day);
        (interval.clone(), timezone.clone(), start)
    };
    if time(&export) != time(&old) {
        // Some hours may be in two files, but none is missing.
        export.exported_until = export.floor(old.exported_until);
    }
    sqlx::query(
        "UPDATE batch_exports SET name = $2, interval = $3, format = $4, bucket = $5, region = $6,
             endpoint = $7, prefix = $8, credentials = $9, include_events = $10,
             exclude_events = $11, enabled = $12, disabled_reason = $13, exported_until = $14,
             moved_note = $15, timezone = $16, start_hour = $17, start_day = $18, ends_at = $19,
             compression = $20, encryption = $21, kms_key_id = $22, filters = $23,
             updated_at = now()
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
    .bind(export.timezone)
    .bind(export.start_hour)
    .bind(export.start_day)
    .bind(export.ends_at)
    .bind(export.compression)
    .bind(export.encryption)
    .bind(export.kms_key_id)
    .bind(export.filters)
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

/// Brings back a deleted one, as it was. After an hour it is gone, as its access key is not kept
/// longer.
#[utoipa::path(post, path = "/api/projects/{team_id}/batch_exports/{id}/restore",
    operation_id = "restoreBatchExport", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = ExportView), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn restore(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
) -> Result<Json<ExportView>, ApiError> {
    let (team, id) = path(ids)?;
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    // Others can have been made since it was deleted.
    has_room(&context, team).await?;
    let mut transaction = context.postgres.begin().await?;
    let restored = sqlx::query(
        "UPDATE batch_exports SET deleted_at = NULL, updated_at = now()
         WHERE id = $1 AND team_id = $2 AND deleted_at > now() - interval '1 hour'",
    )
    .bind(id)
    .bind(team)
    .execute(&mut *transaction)
    .await?;
    if restored.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    export::resume(&context, &mut transaction, id).await?;
    log(
        &mut transaction,
        &access,
        "BatchExport",
        id,
        "restored",
        json!({}),
    )
    .await?;
    transaction.commit().await?;
    let row = find(&context.postgres, team, id).await?;
    let last = last_run(&context, id).await?;
    Ok(Json(view(row, last)))
}

/// Files that were written stay, and it can be restored for an hour.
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
        "UPDATE batch_exports SET deleted_at = now()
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

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(default)]
#[into_params(parameter_in = Query)]
struct RunQuery {
    offset: Option<i64>,
    /// `waiting`, `running`, `done`, `failed` or `cancelled`, or several with commas.
    status: Option<String>,
    /// Of the time that a file is about: `-7d`, a date, or a time.
    date_from: Option<String>,
    date_to: Option<String>,
    /// Those that were begun last first, and not those about the newest time.
    latest: bool,
    /// Only those of this backfill.
    backfill: Option<i64>,
}

/// The newest hours, days or weeks first.
#[utoipa::path(get, path = "/api/projects/{team_id}/batch_exports/{id}/runs",
    operation_id = "listBatchExportRuns", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), RunQuery),
    responses((status = 200, body = ExportRunPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn runs(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
    page: Result<Query<RunQuery>, QueryRejection>,
) -> Result<Json<ExportRunPage>, ApiError> {
    const PAGE: i64 = 100;
    let (team, id) = path(ids)?;
    let access = context
        .auth
        .team(&headers, team, Scope::read(SCOPE))
        .await?;
    find(&context.postgres, team, id).await?;
    let input = query(page)?;
    let offset = input.offset.unwrap_or(0).max(0);
    let states = input.status.filter(|states| !states.is_empty());
    let states =
        states.map(|states| -> Vec<String> { states.split(',').map(str::to_owned).collect() });
    let (from, to) = times(
        &access.team,
        input.date_from.as_deref(),
        input.date_to.as_deref(),
    )?;
    let order = match input.latest {
        true => "coalesce(finished_at, now()) DESC, id DESC",
        false => "data_from DESC, id DESC",
    };
    let sql = format!(
        "SELECT {RUN_COLUMNS} FROM batch_export_runs WHERE export_id = $1
             AND ($4::text[] IS NULL OR status = ANY($4))
             AND ($5::timestamptz IS NULL OR data_to > $5)
             AND ($6::timestamptz IS NULL OR data_from <= $6)
             AND ($7::bigint IS NULL OR backfill_id = $7)
         ORDER BY {order} LIMIT $2 OFFSET $3"
    );
    let results: Vec<ExportRun> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .bind(PAGE)
        .bind(offset)
        .bind(states)
        .bind(from)
        .bind(to)
        .bind(input.backfill)
        .fetch_all(&context.postgres)
        .await?;
    let next = (results.len() as i64 == PAGE).then(|| offset + PAGE);
    Ok(Json(ExportRunPage { results, next }))
}

async fn find_run(
    db: &mut sqlx::PgConnection,
    export: Uuid,
    run: i64,
) -> Result<ExportRun, ApiError> {
    let sql = format!(
        "SELECT {RUN_COLUMNS} FROM batch_export_runs WHERE export_id = $1 AND id = $2 FOR UPDATE"
    );
    let row = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(export);
    Ok(row.bind(run).fetch_one(db).await?)
}

/// Writes the file of a run again, with the settings of now.
#[utoipa::path(post, path = "/api/projects/{team_id}/batch_exports/{id}/runs/{run}/retry",
    operation_id = "retryBatchExportRun", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), ("run" = i64, Path)),
    responses((status = 200, body = ExportRun), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody)))]
async fn retry_run(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid, i64)>, PathRejection>,
) -> Result<Json<ExportRun>, ApiError> {
    let (team, id, run) = path(ids)?;
    context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    find(&context.postgres, team, id).await?;
    let mut transaction = context.postgres.begin().await?;
    let old = find_run(&mut transaction, id, run).await?;
    if ["waiting", "running"].contains(&old.status.as_str()) {
        return Err(ApiError::Conflict("This run is not over.".into()));
    }
    export::add_run(
        &context,
        &mut transaction,
        id,
        old.data_from,
        old.data_to,
        None,
    )
    .await?;
    let new = find_run(&mut transaction, id, run).await?;
    transaction.commit().await?;
    Ok(Json(new))
}

/// Stops a run. A file that is half done is taken away.
#[utoipa::path(post, path = "/api/projects/{team_id}/batch_exports/{id}/runs/{run}/cancel",
    operation_id = "cancelBatchExportRun", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), ("run" = i64, Path)),
    responses((status = 200, body = ExportRun), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody)))]
async fn cancel_run(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid, i64)>, PathRejection>,
) -> Result<Json<ExportRun>, ApiError> {
    let (team, id, run) = path(ids)?;
    context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    find(&context.postgres, team, id).await?;
    let mut transaction = context.postgres.begin().await?;
    find_run(&mut transaction, id, run).await?;
    let done = sqlx::query(
        "UPDATE batch_export_runs SET status = 'cancelled', finished_at = now()
         WHERE id = $1 AND status IN ('waiting', 'running')",
    )
    .bind(run)
    .execute(&mut *transaction)
    .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::Conflict("This run is over already.".into()));
    }
    let new = find_run(&mut transaction, id, run).await?;
    transaction.commit().await?;
    Ok(Json(new))
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
struct BackfillView {
    id: i64,
    data_from: DateTime<Utc>,
    data_to: DateTime<Utc>,
    /// Files in all, and how many of them are over, also with an error.
    runs: i32,
    finished: i64,
    failed: i64,
    /// Of the files so far.
    rows: i64,
    /// `running`, `done`, `failed` if one of its files did, or `cancelled`.
    status: String,
    /// `id`, `first_name` and `email`.
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    created_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
}

/// Files of a past time that somebody has asked for, the last first.
#[utoipa::path(get, path = "/api/projects/{team_id}/batch_exports/{id}/backfills",
    operation_id = "listBatchExportBackfills", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = Vec<BackfillView>), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn backfills(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
) -> Result<Json<Vec<BackfillView>>, ApiError> {
    let (team, id) = path(ids)?;
    context
        .auth
        .team(&headers, team, Scope::read(SCOPE))
        .await?;
    find(&context.postgres, team, id).await?;
    // A file that a later backfill has taken over is over for this one.
    let rows = sqlx::query_as(
        "SELECT b.id, b.data_from, b.data_to, b.runs, b.runs - s.open AS finished, s.failed, s.rows,
             CASE WHEN b.cancelled_at IS NOT NULL THEN 'cancelled' WHEN s.open > 0 THEN 'running'
                 WHEN s.failed > 0 THEN 'failed' ELSE 'done' END AS status,
             CASE WHEN u.id IS NOT NULL THEN jsonb_build_object(
                 'id', u.id, 'first_name', u.name, 'email', u.email) END AS created_by,
             b.created_at,
             CASE WHEN b.cancelled_at IS NOT NULL THEN b.cancelled_at
                 WHEN s.open = 0 THEN s.last END AS finished_at
         FROM batch_export_backfills b
         LEFT JOIN users u ON u.id = b.created_by
         CROSS JOIN LATERAL (
             SELECT count(*) FILTER (WHERE status IN ('waiting', 'running')) AS open,
                 count(*) FILTER (WHERE status = 'failed') AS failed,
                 coalesce(sum(rows), 0)::bigint AS rows, max(finished_at) AS last
             FROM batch_export_runs WHERE backfill_id = b.id) s
         WHERE b.export_id = $1 ORDER BY b.id DESC LIMIT 200",
    )
    .bind(id)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(rows))
}

/// Stops what is not done of a backfill. Files that were written stay.
#[utoipa::path(post,
    path = "/api/projects/{team_id}/batch_exports/{id}/backfills/{backfill}/cancel",
    operation_id = "cancelBatchExportBackfill", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), ("backfill" = i64, Path)),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)))]
async fn cancel_backfill(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid, i64)>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    let (team, id, backfill) = path(ids)?;
    context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    find(&context.postgres, team, id).await?;
    let mut transaction = context.postgres.begin().await?;
    let known: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM batch_export_backfills WHERE id = $1 AND export_id = $2 FOR UPDATE",
    )
    .bind(backfill)
    .bind(id)
    .fetch_optional(&mut *transaction)
    .await?;
    known.ok_or(ApiError::NotFound)?;
    let stopped = sqlx::query(
        "UPDATE batch_export_runs SET status = 'cancelled', finished_at = now()
         WHERE backfill_id = $1 AND status IN ('waiting', 'running')",
    )
    .bind(backfill)
    .execute(&mut *transaction)
    .await?;
    if stopped.rows_affected() == 0 {
        return Err(ApiError::Conflict("This backfill is over already.".into()));
    }
    sqlx::query("UPDATE batch_export_backfills SET cancelled_at = now() WHERE id = $1")
        .bind(backfill)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Times without files are left out.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
struct ExportPoint {
    at: DateTime<Utc>,
    done: i64,
    failed: i64,
    cancelled: i64,
    rows: i64,
    bytes: i64,
}

/// Files by the time when they were finished.
#[utoipa::path(get, path = "/api/projects/{team_id}/batch_exports/{id}/metrics",
    operation_id = "getBatchExportMetrics", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), MetricQuery),
    responses((status = 200, body = Vec<ExportPoint>), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn metrics(
    State(context): State<Context>,
    headers: HeaderMap,
    ids: Result<Path<(TeamId, Uuid)>, PathRejection>,
    filter: Result<Query<MetricQuery>, QueryRejection>,
) -> Result<Json<Vec<ExportPoint>>, ApiError> {
    let (team, id) = path(ids)?;
    let access = context
        .auth
        .team(&headers, team, Scope::read(SCOPE))
        .await?;
    find(&context.postgres, team, id).await?;
    let (from, to, interval) = query(filter)?.read(&access.team)?;
    let points = sqlx::query_as(
        "SELECT date_trunc($4, finished_at, $5) AS at,
             count(*) FILTER (WHERE status = 'done') AS done,
             count(*) FILTER (WHERE status = 'failed') AS failed,
             count(*) FILTER (WHERE status = 'cancelled') AS cancelled,
             coalesce(sum(rows) FILTER (WHERE status = 'done'), 0)::bigint AS rows,
             coalesce(sum(bytes) FILTER (WHERE status = 'done'), 0)::bigint AS bytes
         FROM batch_export_runs
         WHERE export_id = $1 AND finished_at >= $2 AND finished_at <= $3
         GROUP BY 1 ORDER BY 1 LIMIT 5000",
    )
    .bind(id)
    .bind(from)
    .bind(to)
    .bind(interval)
    .bind(zone(&access.team))
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(points))
}

#[derive(Debug, Deserialize, ToSchema)]
struct Backfill {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
struct BackfillStarted {
    id: i64,
    runs: i32,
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
    let access = context
        .auth
        .team(&headers, team, Scope::write(SCOPE))
        .await?;
    let input: Backfill = read(body)?;
    let export = find(&context.postgres, team, id).await?;
    // Nothing was received before that, and dates of any size cannot be counted with.
    let first = DateTime::from_timestamp(0, 0).unwrap_or_default();
    // The current hour, day or week is not over.
    let end = input.to.min(export.floor(Utc::now()));
    let start = export.floor(input.from.clamp(first, Utc::now()));
    let mut parts = vec![];
    let mut from = start;
    while from < end {
        if parts.len() >= MOST_RUNS {
            let detail = format!("At most {MOST_RUNS} files at once.");
            return Err(ApiError::invalid("from", detail));
        }
        let to = export.next(from);
        parts.push((from, to));
        from = to;
    }
    if parts.is_empty() {
        let detail = "There is no whole hour, day or week in this time that is over.";
        return Err(ApiError::invalid("from", detail));
    }
    let runs = i32::try_from(parts.len()).unwrap_or(i32::MAX);
    let mut transaction = context.postgres.begin().await?;
    let backfill: i64 = sqlx::query_scalar(
        "INSERT INTO batch_export_backfills (export_id, data_from, data_to, runs, created_by)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(id)
    .bind(start)
    .bind(from)
    .bind(runs)
    .bind(access.user_id)
    .fetch_one(&mut *transaction)
    .await?;
    for (from, to) in parts {
        let backfill = Some(backfill);
        export::add_run(&context, &mut transaction, id, from, to, backfill).await?;
    }
    transaction.commit().await?;
    Ok(Json(BackfillStarted { id: backfill, runs }))
}
