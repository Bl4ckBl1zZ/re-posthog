//! Batch exports: the events of each hour or day as one file in S3.
//!
//! An hour is about when events were received, not when they happened, so late events are
//! in the file of the hour in which they came. A run starts once ingestion has stored
//! everything of its hour. Doing it again replaces the file.

use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use app_core::clickhouse::Statement;
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler, NewJob};
use app_core::network::{Client, PRIVATE, Redirects, is_refused};
use app_core::secrets::Secrets;
use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use flate2::Compression;
use flate2::write::GzEncoder;
use http_body_util::{BodyExt as _, Limited};
use object_store::aws::{AmazonS3, AmazonS3Builder};
use object_store::client::{
    HttpClient, HttpConnector, HttpError, HttpErrorKind, HttpRequest, HttpResponse,
    HttpResponseBody, HttpService,
};
use object_store::path::Path;
use object_store::{ClientOptions, ObjectStoreExt as _, RetryConfig, WriteMultipart};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const RUN: &str = "exports.run";
/// For the answer to one query, which waits while the store is slow.
const TIMEOUT: Duration = Duration::from_secs(2 * 3600);
/// The most that the read user may ask for. A file with more rows than `PART_ROWS` is
/// read with several queries, so that none comes near it.
const QUERY_SECONDS: u64 = 300;
pub const PART_ROWS: u64 = 500_000;
const PART: usize = 8 << 20;
/// Of the store to a request. Errors and confirmations take about 1 KB, and somebody can have
/// hundreds at once.
const MAX_ANSWER: usize = 64 << 10;
const ABORT: Duration = Duration::from_secs(3);
/// Time for events that were received at the end of the hour to get into the log.
const MARGIN: chrono::Duration = chrono::Duration::seconds(60);
const MOST_ATTEMPTS: i32 = 8;
/// Runs that are made at once, after a time in which the server was off.
const MOST_RUNS: usize = 100;

#[derive(Default)]
pub struct Counters {
    pub done: AtomicU64,
    pub failed: AtomicU64,
}

pub static COUNTERS: std::sync::LazyLock<Counters> = std::sync::LazyLock::new(Counters::default);

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Export {
    pub id: Uuid,
    pub team_id: TeamId,
    pub name: String,
    /// `hour` or `day`.
    pub interval: String,
    /// `parquet` or `jsonl`.
    pub format: String,
    pub bucket: String,
    pub region: String,
    pub endpoint: Option<String>,
    pub prefix: String,
    pub credentials: String,
    pub include_events: Vec<String>,
    pub exclude_events: Vec<String>,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
    /// Why one that was moved from PostHog is off, and what to check.
    pub moved_note: Option<String>,
    pub exported_until: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub const COLUMNS: &str = "id, team_id, name, interval, format, bucket, region, endpoint, prefix, \
    credentials, include_events, exclude_events, enabled, disabled_reason, moved_note, exported_until, \
    created_at, updated_at";

#[derive(Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub access_key_id: String,
    pub secret_access_key: String,
}

fn purpose(id: Uuid) -> String {
    format!("batch_export:{id}")
}

impl Credentials {
    pub fn seal(&self, secrets: &Secrets, id: Uuid) -> Result<String, ApiError> {
        let text = serde_json::to_string(self).map_err(ApiError::internal)?;
        Ok(secrets.seal_text(&purpose(id), &text))
    }

    pub fn open(secrets: &Secrets, export: &Export) -> Result<Self, String> {
        let text = secrets
            .open_text(&purpose(export.id), &export.credentials)
            .ok();
        let found = text.and_then(|text| serde_json::from_str(&text).ok());
        found.ok_or_else(|| {
            "The access key cannot be read, because SECRET_KEY changed. Enter it again.".into()
        })
    }
}

pub fn length(interval: &str) -> chrono::Duration {
    match interval {
        "hour" => chrono::Duration::hours(1),
        _ => chrono::Duration::days(1),
    }
}

/// The start of the hour or day, in UTC.
pub fn floor(time: DateTime<Utc>, interval: &str) -> DateTime<Utc> {
    let seconds = length(interval).num_seconds();
    let start = time.timestamp().div_euclid(seconds) * seconds;
    DateTime::from_timestamp(start, 0).unwrap_or(time)
}

/// Refuses private addresses, like all requests to places that users choose.
#[derive(Debug, Clone)]
struct Guarded(Client);

impl HttpConnector for Guarded {
    fn connect(&self, _options: &ClientOptions) -> object_store::Result<HttpClient> {
        Ok(HttpClient::new(self.clone()))
    }
}

#[async_trait]
impl HttpService for Guarded {
    async fn call(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        let refused = |why: String| HttpError::new_boxed(HttpErrorKind::InvalidRequest, why.into());
        let (client, _) = self.0.to(&request.uri().to_string()).map_err(refused)?;
        let answer = client.call(request).await?;
        Ok(answer.map(|body| HttpResponseBody::new(Limited::new(body, MAX_ANSWER).map_err(cut))))
    }
}

/// The library reads answers and errors whole, and they can come from anybody's server.
fn cut(error: Box<dyn std::error::Error + Send + Sync>) -> HttpError {
    match error.downcast::<HttpError>() {
        Ok(error) => *error,
        Err(error) => HttpError::new_boxed(HttpErrorKind::Unknown, error),
    }
}

pub fn store(
    context: &Context,
    export: &Export,
    credentials: &Credentials,
) -> Result<AmazonS3, String> {
    let endpoint = export.endpoint.as_deref();
    let network = context.config.network();
    if let Some(endpoint) = endpoint {
        network.check(endpoint)?;
    }
    let client = network.client(Duration::from_secs(300), Redirects::Refused);
    let client = client.map_err(|_| "This server cannot send requests now.".to_owned())?;
    let is_plain = endpoint.is_some_and(|endpoint| endpoint.starts_with("http://"));
    let mut builder = AmazonS3Builder::new()
        .with_bucket_name(&export.bucket)
        .with_region(&export.region)
        .with_access_key_id(&credentials.access_key_id)
        .with_secret_access_key(&credentials.secret_access_key)
        .with_allow_http(is_plain)
        .with_http_connector(Guarded(client))
        // The job tries the whole file again.
        .with_retry(RetryConfig {
            max_retries: 4,
            retry_timeout: Duration::from_secs(60),
            ..RetryConfig::default()
        });
    if let Some(endpoint) = endpoint {
        builder = builder
            .with_endpoint(endpoint)
            .with_virtual_hosted_style_request(false);
    }
    builder.build().map_err(|error| describe(&error))
}

/// For the people of the project. The whole text of the library can have the address with
/// its signature.
pub fn describe(error: &object_store::Error) -> String {
    use object_store::Error;
    if is_refused(error) {
        return PRIVATE.into();
    }
    let code = |text: &str| {
        let start = text.find("<Code>")? + 6;
        let code = text[start..].split('<').next()?;
        code.chars()
            .all(|c| c.is_ascii_alphanumeric())
            .then(|| code.to_owned())
    };
    match (error, code(&error.to_string())) {
        (_, Some(code)) => format!("The store refused it: {code}."),
        (Error::NotFound { .. }, _) => "The bucket does not exist.".into(),
        (Error::PermissionDenied { .. } | Error::Unauthenticated { .. }, _) => {
            "The access key may not write to the bucket.".into()
        }
        _ => "The store does not answer, or not as S3 does.".into(),
    }
}

/// Such as `exports/2026/12/22/13/2026-12-22T13-00-00Z--2026-12-22T14-00-00Z.parquet`.
pub fn file_name(export: &Export, from: DateTime<Utc>, to: DateTime<Utc>) -> String {
    let folder = match export.interval.as_str() {
        "hour" => from.format("%Y/%m/%d/%H"),
        _ => from.format("%Y/%m/%d"),
    };
    let format = "%Y-%m-%dT%H-%M-%SZ";
    let ending = match export.format.as_str() {
        "parquet" => "parquet",
        _ => "jsonl.gz",
    };
    let name = format!(
        "{folder}/{}--{}.{ending}",
        from.format(format),
        to.format(format)
    );
    match export.prefix.trim_matches('/') {
        "" => name,
        prefix => format!("{prefix}/{name}"),
    }
}

/// Makes the runs that are due.
pub struct Schedule;

fn retry(error: impl std::fmt::Display) -> JobError {
    JobError::Retry(error.to_string())
}

pub fn run_job(id: i64) -> NewJob {
    NewJob {
        unique_key: Some(id.to_string()),
        max_attempts: MOST_ATTEMPTS as u32,
        ..NewJob::new(RUN, json!({"run": id}))
    }
}

#[async_trait]
impl JobHandler for Schedule {
    fn kind(&self) -> &'static str {
        "exports.schedule"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(60))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        schedule(context, Utc::now()).await.map_err(retry)
    }
}

pub async fn schedule(context: &Context, now: DateTime<Utc>) -> Result<(), ApiError> {
    let sql = format!(
        "SELECT {COLUMNS} FROM batch_exports
         WHERE enabled AND deleted_at IS NULL AND exported_until < $1
             AND team_id IN (SELECT id FROM live_teams)"
    );
    let due: Vec<Export> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(now - chrono::Duration::hours(1))
        .fetch_all(&context.postgres)
        .await?;
    if due.is_empty() {
        return Ok(());
    }
    let lag = app_ingest::metrics(&*context.log).await.ingest.seconds;
    let stored = now - chrono::Duration::seconds(lag.min(1 << 32) as i64) - MARGIN;
    for export in due {
        let length = length(&export.interval);
        let mut from = export.exported_until;
        let mut transaction = context.postgres.begin().await?;
        let mut count = 0;
        while from + length <= stored && count < MOST_RUNS {
            add_run(context, &mut transaction, export.id, from, from + length).await?;
            from += length;
            count += 1;
        }
        // Not if the interval was changed in the meantime.
        let moved = sqlx::query(
            "UPDATE batch_exports SET exported_until = $2
             WHERE id = $1 AND exported_until = $3 AND interval = $4 AND enabled",
        )
        .bind(export.id)
        .bind(from)
        .bind(export.exported_until)
        .bind(&export.interval)
        .execute(&mut *transaction)
        .await?;
        if moved.rows_affected() == 1 {
            transaction.commit().await?;
        }
    }
    Ok(())
}

/// A run for the same time is done again.
pub async fn add_run(
    context: &Context,
    db: &mut sqlx::PgConnection,
    export: Uuid,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<i64, ApiError> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO batch_export_runs (export_id, data_from, data_to) VALUES ($1, $2, $3)
         ON CONFLICT (export_id, data_from, data_to) DO UPDATE
             SET status = 'waiting', attempts = 0, error = NULL, finished_at = NULL
         RETURNING id",
    )
    .bind(export)
    .bind(from)
    .bind(to)
    .fetch_one(&mut *db)
    .await?;
    context.jobs.enqueue_in(db, run_job(id)).await?;
    Ok(id)
}

pub struct Run;

#[async_trait]
impl JobHandler for Run {
    fn kind(&self) -> &'static str {
        RUN
    }

    /// Each one reads much from ClickHouse.
    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        let id = payload["run"].as_i64();
        let id = id.ok_or_else(|| JobError::Fatal("payload".into()))?;
        run(context, id, &stop).await
    }
}

async fn run(context: &Context, id: i64, stop: &CancellationToken) -> Result<(), JobError> {
    let postgres = &context.postgres;
    let started: Option<(Uuid, DateTime<Utc>, DateTime<Utc>, i32)> = sqlx::query_as(
        "UPDATE batch_export_runs SET status = 'running', attempts = attempts + 1
         WHERE id = $1 AND status <> 'done' RETURNING export_id, data_from, data_to, attempts",
    )
    .bind(id)
    .fetch_optional(postgres)
    .await
    .map_err(retry)?;
    let Some((export, from, to, attempts)) = started else {
        return Ok(());
    };
    let sql = format!("SELECT {COLUMNS} FROM batch_exports WHERE id = $1 AND deleted_at IS NULL");
    let export: Option<Export> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(export)
        .fetch_optional(postgres)
        .await
        .map_err(retry)?;
    let Some(export) = export else {
        return Ok(());
    };
    let error = match write(context, &export, from, to, PART_ROWS, stop).await {
        Ok(written) => {
            COUNTERS.done.fetch_add(1, Relaxed);
            sqlx::query(
                "UPDATE batch_export_runs SET status = 'done', rows = $2, bytes = $3, file = $4,
                     error = NULL, finished_at = now() WHERE id = $1",
            )
            .bind(id)
            .bind(written.rows as i64)
            .bind(written.bytes as i64)
            .bind(written.file)
            .execute(postgres)
            .await
            .map_err(retry)?;
            return Ok(());
        }
        Err(error) => error,
    };
    if stop.is_cancelled() {
        // It is not to blame for that.
        sqlx::query(
            "UPDATE batch_export_runs SET status = 'waiting', attempts = attempts - 1 WHERE id = $1",
        )
        .bind(id)
        .execute(postgres)
        .await
        .map_err(retry)?;
        return Err(retry("stopped"));
    }
    COUNTERS.failed.fetch_add(1, Relaxed);
    let is_last = attempts >= MOST_ATTEMPTS;
    sqlx::query(
        "UPDATE batch_export_runs SET status = CASE WHEN $3 THEN 'failed' ELSE 'waiting' END,
             error = $2, finished_at = CASE WHEN $3 THEN now() END WHERE id = $1",
    )
    .bind(id)
    .bind(&error)
    .bind(is_last)
    .execute(postgres)
    .await
    .map_err(retry)?;
    if !is_last {
        return Err(retry("the export failed"));
    }
    // After several files in a row nobody seems to look after it.
    sqlx::query(
        "UPDATE batch_exports SET enabled = false, updated_at = now(),
             disabled_reason = 'The last 5 runs failed.'
         WHERE id = $1 AND enabled AND (
             SELECT count(*) = 5 AND bool_and(status = 'failed') FROM (
                 SELECT status FROM batch_export_runs
                 WHERE export_id = $1 AND status IN ('done', 'failed')
                 ORDER BY finished_at DESC LIMIT 5) AS last)",
    )
    .bind(export.id)
    .execute(postgres)
    .await
    .map_err(retry)?;
    Err(JobError::Fatal("the export failed too often".into()))
}

pub struct Written {
    pub rows: u64,
    pub bytes: u64,
    pub file: String,
}

const CONDITION: &str = "team_id = {team:Int64} \
    AND created_at >= fromUnixTimestamp64Micro({from:Int64}, 'UTC') \
    AND created_at < fromUnixTimestamp64Micro({to:Int64}, 'UTC') \
    AND (empty({include:Array(String)}) OR event IN {include:Array(String)}) \
    AND event NOT IN {exclude:Array(String)}";

/// The events table as it is, with JSON as text. Copied events are left out: they are not
/// new, and have the time when the old instance received them.
fn select(columns: &str) -> String {
    format!("SELECT {columns} FROM events WHERE {CONDITION} AND NOT historical_migration")
}

/// From a time to just before another.
type Span = (DateTime<Utc>, DateTime<Utc>);

/// The minutes from `from` to `to` in groups of up to `most` events, and their number.
/// A minute with more is a group of its own.
async fn parts(
    context: &Context,
    export: &Export,
    (from, to): Span,
    most: u64,
) -> Result<(Vec<Span>, u64), app_core::clickhouse::Error> {
    #[derive(Deserialize)]
    struct Minute {
        minute: i64,
        events: u64,
    }
    let columns = "toUnixTimestamp(toStartOfMinute(created_at)) AS minute, count() AS events";
    let sql = format!("{} GROUP BY minute ORDER BY minute", select(columns));
    let statement = ask(context, export, (from, to), sql);
    let statement = statement.setting("output_format_json_quote_64bit_integers", 0);
    let mut parts = vec![];
    let (mut start, mut in_part, mut rows) = (from, 0, 0);
    for Minute { minute, events } in statement.rows().await? {
        let minute = DateTime::from_timestamp(minute, 0).unwrap_or(from);
        if in_part > 0 && in_part + events > most && minute > start {
            parts.push((start, minute));
            (start, in_part) = (minute, 0);
        }
        in_part += events;
        rows += events;
    }
    parts.push((start, to));
    Ok((parts, rows))
}

fn ask<'a>(context: &'a Context, export: &Export, (from, to): Span, sql: String) -> Statement<'a> {
    context
        .clickhouse_read
        .statement(sql)
        .param("team", export.team_id)
        .param("from", from.timestamp_micros())
        .param("to", to.timestamp_micros())
        .param_array("include", &export.include_events)
        .param_array("exclude", &export.exclude_events)
        .timeout(TIMEOUT)
        .setting("max_execution_time", QUERY_SECONDS)
        .setting("max_threads", 2)
}

fn unreadable(export: &Export, error: &app_core::clickhouse::Error) -> String {
    tracing::warn!(%error, export = %export.id, "an export cannot read events");
    "The events could not be read. It is tried again.".to_owned()
}

fn stopped() -> String {
    "The server stopped.".to_owned()
}

/// Parquet files cannot be joined, so each part becomes a file. The parts of a JSON file
/// follow each other in one.
pub async fn write(
    context: &Context,
    export: &Export,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    part_rows: u64,
    stop: &CancellationToken,
) -> Result<Written, String> {
    let credentials = Credentials::open(&context.secrets, export)?;
    let store = store(context, export, &credentials)?;
    let name = file_name(export, from, to);
    let parts = parts(context, export, (from, to), part_rows);
    let parts = stop.run_until_cancelled(parts).await.ok_or_else(stopped)?;
    let (parts, rows) = parts.map_err(|error| unreadable(export, &error))?;
    let mut file = name.clone();
    let mut bytes = 0;
    if export.format == "parquet" {
        for (index, part) in parts.iter().enumerate() {
            let name = match index {
                0 => name.clone(),
                _ => part_name(&name, index + 1),
            };
            bytes += write_file(context, export, &store, &name, &[*part], stop).await?;
        }
        if parts.len() > 1 {
            file = format!("{name} and {} more", parts.len() - 1);
        }
    } else {
        bytes = write_file(context, export, &store, &name, &parts, stop).await?;
    }
    Ok(Written { rows, bytes, file })
}

/// `a.parquet` to `a.part-2.parquet`.
fn part_name(name: &str, number: usize) -> String {
    let stem = name.strip_suffix(".parquet").unwrap_or(name);
    format!("{stem}.part-{number}.parquet")
}

/// The number of bytes in the file.
async fn write_file(
    context: &Context,
    export: &Export,
    store: &AmazonS3,
    name: &str,
    parts: &[Span],
    stop: &CancellationToken,
) -> Result<u64, String> {
    let path = Path::parse(name).map_err(|_| "The folder is not valid.".to_owned())?;
    let upload = store.put_multipart(&path).await;
    let upload = upload.map_err(|error| describe(&error))?;
    // Parts of a file that is never finished stay in the store, and cost money. An upload
    // aborts only when it is told to, so every way out does that.
    let mut upload = WriteMultipart::new_with_chunk_size(upload, PART);
    let filled = stop.run_until_cancelled(fill(context, export, &mut upload, parts));
    let filled = filled.await.unwrap_or_else(|| Err(stopped()));
    match filled {
        Ok(bytes) => {
            upload.finish().await.map_err(|error| describe(&error))?;
            Ok(bytes)
        }
        Err(error) => {
            // A server that stops has only some seconds.
            let _ = tokio::time::timeout(ABORT, upload.abort()).await;
            Err(error)
        }
    }
}

async fn fill(
    context: &Context,
    export: &Export,
    upload: &mut WriteMultipart,
    parts: &[Span],
) -> Result<u64, String> {
    let is_parquet = export.format == "parquet";
    let columns = "toString(uuid) AS uuid, event, distinct_id, timestamp, \
        created_at AS received_at, properties, elements_chain, toString(person_id) AS person_id, \
        person_properties, session_id, team_id";
    let format = if is_parquet { "Parquet" } else { "JSONEachRow" };
    // A batch that ClickHouse got twice, see "No visible duplicates" in docs/architecture.md.
    // Unlike `FINAL`, this keeps only the keys in memory.
    let sql = format!(
        "{} LIMIT 1 BY toDate(events.timestamp), events.event, cityHash64(events.distinct_id), \
         events.uuid FORMAT {format}",
        select(columns)
    );
    let broken = |_| "The file cannot be compressed.".to_owned();
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    let mut bytes = 0;
    for part in parts {
        let statement = ask(context, export, *part, sql.clone());
        let statement = match is_parquet {
            true => statement
                .setting("output_format_parquet_string_as_string", 1)
                .setting("output_format_parquet_row_group_size_bytes", 64 << 20)
                .setting("output_format_parquet_compression_method", "zstd"),
            false => statement
                .setting("output_format_json_quote_64bit_integers", 0)
                .setting("date_time_output_format", "iso"),
        };
        let mut answer = statement
            .read()
            .await
            .map_err(|error| unreadable(export, &error))?;
        while let Some(data) = answer
            .part()
            .await
            .map_err(|error| unreadable(export, &error))?
        {
            let data = if is_parquet {
                data
            } else {
                gzip.write_all(&data).map_err(broken)?;
                Bytes::from(std::mem::take(gzip.get_mut()))
            };
            bytes += data.len() as u64;
            upload.write(&data);
            let room = upload.wait_for_capacity(3).await;
            room.map_err(|error| describe(&error))?;
        }
    }
    if !is_parquet {
        let rest = gzip.finish().map_err(broken)?;
        bytes += rest.len() as u64;
        upload.write(&rest);
    }
    Ok(bytes)
}

/// Writes and deletes a small file.
pub async fn check(
    context: &Context,
    export: &Export,
    credentials: &Credentials,
) -> Result<(), String> {
    let store = store(context, export, credentials)?;
    let name = format!("{}/connection-test.txt", export.prefix.trim_matches('/'));
    let path = Path::parse(name.trim_start_matches('/'));
    let path = path.map_err(|_| "The folder is not valid.".to_owned())?;
    let work = async {
        store.put(&path, Bytes::from_static(b"test").into()).await?;
        // A key that may only write is enough for exports.
        let _ = store.delete(&path).await;
        Ok::<_, object_store::Error>(())
    };
    match tokio::time::timeout(Duration::from_secs(20), work).await {
        Ok(result) => result.map_err(|error| describe(&error)),
        Err(_) => Err("The store did not answer in time.".into()),
    }
}
