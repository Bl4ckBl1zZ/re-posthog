//! Batch exports: the events of each hour, day or week as one file in S3.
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
use app_query::engine;
use app_query::filters::{Scope, check_complete};
use app_query::hogql::{self, ParamValue, Params};
use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, Datelike as _, Days, NaiveDate, NaiveTime, TimeZone as _, Utc};
use flate2::Compression;
use flate2::write::GzEncoder;
use http_body_util::{BodyExt as _, Limited};
use object_store::aws::{AmazonS3, AmazonS3Builder, AmazonS3ConfigKey};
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
    /// `hour`, `day` or `week`.
    pub interval: String,
    /// When days and weeks begin: in this zone, at this hour, and on this day from 0, Sunday.
    pub timezone: String,
    pub start_hour: i16,
    pub start_day: i16,
    /// Nothing that was received from then on is exported.
    pub ends_at: Option<DateTime<Utc>>,
    /// `parquet` or `jsonl`.
    pub format: String,
    /// See [`compressions`]. `None`: the first of them.
    pub compression: Option<String>,
    /// `AES256` or `aws:kms`.
    pub encryption: Option<String>,
    pub kms_key_id: Option<String>,
    pub bucket: String,
    pub region: String,
    pub endpoint: Option<String>,
    pub prefix: String,
    pub credentials: String,
    pub include_events: Vec<String>,
    pub exclude_events: Vec<String>,
    /// Property filters, as a list.
    pub filters: Value,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
    /// Why one that was moved from PostHog is off, and what to check.
    pub moved_note: Option<String>,
    pub exported_until: DateTime<Utc>,
    /// `id`, `first_name` and `email`.
    pub created_by: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub const COLUMNS: &str = "id, team_id, name, interval, timezone, start_hour, start_day, ends_at, \
    format, compression, encryption, kms_key_id, bucket, region, endpoint, prefix, credentials, \
    include_events, exclude_events, filters, enabled, disabled_reason, moved_note, exported_until, \
    (SELECT jsonb_build_object('id', u.id, 'first_name', u.name, 'email', u.email) \
        FROM users u WHERE u.id = batch_exports.created_by) AS created_by, \
    created_at, updated_at";

/// What a format can be compressed with, the usual one first.
pub fn compressions(format: &str) -> &'static [&'static str] {
    match format {
        "parquet" => &["zstd", "snappy", "gzip", "lz4", "brotli", "none"],
        _ => &["gzip", "none"],
    }
}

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

impl Export {
    fn compression(&self) -> &str {
        let usual = compressions(&self.format).first().copied();
        self.compression
            .as_deref()
            .unwrap_or(usual.unwrap_or("none"))
    }

    /// The day in the zone of the export, at the hour when its files begin. An hour that a
    /// change of the clock leaves out is the next one.
    fn at(&self, day: NaiveDate) -> DateTime<Utc> {
        let zone: chrono_tz::Tz = self.timezone.parse().unwrap_or(chrono_tz::UTC);
        let hour = u32::try_from(self.start_hour).unwrap_or_default();
        let time = NaiveTime::from_hms_opt(hour, 0, 0).unwrap_or_default();
        let local = day.and_time(time);
        let found = zone.from_local_datetime(&local).earliest();
        let found = found.or_else(|| {
            let later = local + chrono::Duration::hours(1);
            zone.from_local_datetime(&later).earliest()
        });
        found.map_or_else(|| local.and_utc(), |time| time.with_timezone(&Utc))
    }

    /// The start of the hour, day or week in which this time is.
    pub fn floor(&self, time: DateTime<Utc>) -> DateTime<Utc> {
        if self.interval == "hour" {
            let start = time.timestamp().div_euclid(3600) * 3600;
            return DateTime::from_timestamp(start, 0).unwrap_or(time);
        }
        let zone: chrono_tz::Tz = self.timezone.parse().unwrap_or(chrono_tz::UTC);
        let mut day = time.with_timezone(&zone).date_naive();
        let mut step = 1;
        if self.interval == "week" {
            let first = u64::try_from(self.start_day).unwrap_or_default();
            let since = u64::from(day.weekday().num_days_from_sunday()) + 7 - first;
            day = day - Days::new(since % 7);
            step = 7;
        }
        match self.at(day) {
            start if start > time => self.at(day - Days::new(step)),
            start => start,
        }
    }

    /// The end of the hour, day or week in which this time is. A day can have 23 hours.
    pub fn next(&self, time: DateTime<Utc>) -> DateTime<Utc> {
        let start = self.floor(time);
        if self.interval == "hour" {
            return start + chrono::Duration::hours(1);
        }
        let zone: chrono_tz::Tz = self.timezone.parse().unwrap_or(chrono_tz::UTC);
        let step = if self.interval == "week" { 7 } else { 1 };
        self.at(start.with_timezone(&zone).date_naive() + Days::new(step))
    }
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
    match (export.encryption.as_deref(), &export.kms_key_id) {
        (Some("aws:kms"), Some(id)) => builder = builder.with_sse_kms_encryption(id),
        (Some(kind), _) => {
            let key = "aws_server_side_encryption".parse::<AmazonS3ConfigKey>();
            builder = builder.with_config(key.map_err(|error| describe(&error))?, kind);
        }
        (None, _) => {}
    }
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
        _ if export.compression() == "none" => "jsonl",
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
        let mut from = export.exported_until;
        let mut transaction = context.postgres.begin().await?;
        let mut count = 0;
        // The last one is that in which it ends.
        let is_over = |from: DateTime<Utc>| export.ends_at.is_some_and(|end| from >= end);
        while count < MOST_RUNS && !is_over(from) {
            let to = export.next(from);
            if to > stored {
                break;
            }
            add_run(context, &mut transaction, export.id, from, to, None).await?;
            from = to;
            count += 1;
        }
        if count == 0 {
            continue;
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
    backfill: Option<i64>,
) -> Result<i64, ApiError> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO batch_export_runs (export_id, data_from, data_to, backfill_id)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (export_id, data_from, data_to) DO UPDATE
             SET status = 'waiting', attempts = 0, error = NULL, finished_at = NULL,
                 backfill_id = coalesce(excluded.backfill_id, batch_export_runs.backfill_id)
         RETURNING id",
    )
    .bind(export)
    .bind(from)
    .bind(to)
    .bind(backfill)
    .fetch_one(&mut *db)
    .await?;
    context.jobs.enqueue_in(db, run_job(id)).await?;
    Ok(id)
}

/// Puts the runs of an export that was deleted for some time into the queue again.
pub async fn resume(
    context: &Context,
    db: &mut sqlx::PgConnection,
    export: Uuid,
) -> Result<(), ApiError> {
    let sql = "SELECT id FROM batch_export_runs WHERE export_id = $1 AND status = 'waiting'";
    let ids: Vec<i64> = sqlx::query_scalar(sql)
        .bind(export)
        .fetch_all(&mut *db)
        .await?;
    for id in ids {
        context.jobs.enqueue_in(&mut *db, run_job(id)).await?;
    }
    Ok(())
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

/// The export, the time it covers, the number of attempts, and if it has no file yet.
type Started = (Uuid, DateTime<Utc>, DateTime<Utc>, i32, bool);

async fn run(context: &Context, id: i64, stop: &CancellationToken) -> Result<(), JobError> {
    let postgres = &context.postgres;
    let started: Option<Started> = sqlx::query_as(
        "UPDATE batch_export_runs SET status = 'running', attempts = attempts + 1
         WHERE id = $1 AND status NOT IN ('done', 'cancelled')
         RETURNING export_id, data_from, data_to, attempts, file IS NULL",
    )
    .bind(id)
    .fetch_optional(postgres)
    .await
    .map_err(retry)?;
    let Some((export, from, to, attempts, is_first)) = started else {
        return Ok(());
    };
    let sql = format!("SELECT {COLUMNS} FROM batch_exports WHERE id = $1 AND deleted_at IS NULL");
    let export: Option<Export> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(export)
        .fetch_optional(postgres)
        .await
        .map_err(retry)?;
    let Some(export) = export else {
        // It was deleted. Whoever restores it puts what waits into the queue again.
        sqlx::query(
            "UPDATE batch_export_runs SET status = 'waiting', attempts = attempts - 1
             WHERE id = $1 AND status = 'running'",
        )
        .bind(id)
        .execute(postgres)
        .await
        .map_err(retry)?;
        return Ok(());
    };
    let own = stop.child_token();
    let mut finished = vec![];
    let work = write(context, &export, (from, to), PART_ROWS, &own, &mut finished);
    let result = tokio::select! {
        result = work => result,
        // `write` has to take away what is half done, so it is told and not dropped.
        () = cancelled(context, id, &own) => Err(stopped()),
    };
    let error = match result {
        Ok(written) => {
            COUNTERS.done.fetch_add(1, Relaxed);
            sqlx::query(
                "UPDATE batch_export_runs SET status = 'done', rows = $2, bytes = $3, file = $4,
                     error = NULL, finished_at = now() WHERE id = $1 AND status = 'running'",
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
            "UPDATE batch_export_runs SET status = 'waiting', attempts = attempts - 1
             WHERE id = $1 AND status = 'running'",
        )
        .bind(id)
        .execute(postgres)
        .await
        .map_err(retry)?;
        return Err(retry("stopped"));
    }
    if own.is_cancelled() {
        // Without those that are missing, the files of a time look complete and are not. If they
        // were all there before this, they still are.
        if is_first {
            remove(context, &export, &finished).await;
        }
        return put_back(context, id, export.id).await;
    }
    COUNTERS.failed.fetch_add(1, Relaxed);
    let is_last = attempts >= MOST_ATTEMPTS;
    let marked = sqlx::query(
        "UPDATE batch_export_runs SET status = CASE WHEN $3 THEN 'failed' ELSE 'waiting' END,
             error = $2, finished_at = CASE WHEN $3 THEN now() END
         WHERE id = $1 AND status = 'running'",
    )
    .bind(id)
    .bind(&error)
    .bind(is_last)
    .execute(postgres)
    .await
    .map_err(retry)?;
    if marked.rows_affected() == 0 {
        // Somebody has cancelled it.
        return Ok(());
    }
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

/// After somebody has stopped a run. One that was cancelled stays as it is. If the export was
/// deleted, the run waits until somebody restores it, see [`resume`].
async fn put_back(context: &Context, id: i64, export: Uuid) -> Result<(), JobError> {
    let waits = sqlx::query(
        "UPDATE batch_export_runs SET status = 'waiting', attempts = attempts - 1
         WHERE id = $1 AND status = 'running'",
    )
    .bind(id)
    .execute(&context.postgres)
    .await
    .map_err(retry)?;
    let is_back: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM batch_exports WHERE id = $1 AND deleted_at IS NULL)",
    )
    .bind(export)
    .fetch_one(&context.postgres)
    .await
    .map_err(retry)?;
    match waits.rows_affected() > 0 && is_back {
        // It was restored before the run was among those that wait.
        true => Err(retry("the export was restored")),
        false => Ok(()),
    }
}

/// Files of a run that was stopped. A key that may only write leaves them there.
async fn remove(context: &Context, export: &Export, names: &[String]) {
    let Ok(credentials) = Credentials::open(&context.secrets, export) else {
        return;
    };
    let Ok(store) = store(context, export, &credentials) else {
        return;
    };
    for path in names.iter().filter_map(|name| Path::parse(name).ok()) {
        if !matches!(
            tokio::time::timeout(ABORT, store.delete(&path)).await,
            Ok(Ok(()))
        ) {
            tracing::warn!(export = %export.id, "a file of an export that was stopped stays");
            return;
        }
    }
}

/// Tells the work of a run to stop when somebody has cancelled the run or deleted the export.
/// Never ends itself, so that the work can clean up.
async fn cancelled(context: &Context, id: i64, own: &CancellationToken) {
    loop {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let is_over = sqlx::query_scalar(
            "SELECT r.status = 'cancelled' OR e.deleted_at IS NOT NULL
             FROM batch_export_runs r JOIN batch_exports e ON e.id = r.export_id WHERE r.id = $1",
        )
        .bind(id)
        .fetch_optional(&context.postgres)
        .await;
        // A database that does not answer now says nothing about the run.
        let is_over: Option<bool> = is_over.unwrap_or_default();
        if is_over == Some(true) {
            own.cancel();
            std::future::pending::<()>().await;
        }
    }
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

/// The property filters of an export as a query that finds the events, with its values. They
/// are compiled for each run, as cohorts and settings change. The error is for people.
pub struct Chosen(Option<(String, Params)>);

impl Chosen {
    pub async fn new(
        context: &Context,
        team: std::sync::Arc<app_core::teams::Team>,
        filters: &Value,
        (from, to): Span,
    ) -> Result<Self, ApiError> {
        /// Only there because each query has a limit.
        const ALL: u64 = 1_000_000_000_000;
        if filters.as_array().is_none_or(Vec::is_empty) {
            return Ok(Self(None));
        }
        let wrong = |error: hogql::Error| ApiError::invalid("filters", error.message);
        // One that is left out would export more than it says.
        check_complete(filters).map_err(wrong)?;
        let target = engine::target(context, team).await?;
        let condition = target.filter("events", Scope::Event, filters);
        let condition = condition.map_err(wrong)?;
        let time = |time: DateTime<Utc>| time.format("%Y-%m-%d %H:%M:%S%.6f").to_string();
        let query = format!(
            "SELECT uuid FROM events WHERE created_at >= toDateTime64('{}', 6, 'UTC') \
             AND created_at < toDateTime64('{}', 6, 'UTC') AND ({condition})",
            time(from),
            time(to)
        );
        let query = hogql::parse_query(&query).map_err(wrong)?;
        let options = hogql::Options {
            default_limit: ALL,
            max_limit: ALL,
            ..hogql::Options::default()
        };
        let compiled = hogql::compile(&query, &target.environment, &options).map_err(wrong)?;
        Ok(Self(Some((compiled.sql, compiled.params))))
    }
}

/// The events table as it is, with JSON as text. Copied events are left out: they are not
/// new, and have the time when the old instance received them.
fn select(columns: &str, chosen: &Chosen) -> String {
    let only = chosen.0.as_ref();
    let only = only.map_or(String::new(), |(sql, _)| format!(" AND uuid IN ({sql})"));
    format!("SELECT {columns} FROM events WHERE {CONDITION} AND NOT historical_migration{only}")
}

/// From a time to just before another.
type Span = (DateTime<Utc>, DateTime<Utc>);

/// The minutes from `from` to `to` in groups of up to `most` events, and their number.
/// A minute with more is a group of its own.
async fn parts(
    context: &Context,
    export: &Export,
    chosen: &Chosen,
    (from, to): Span,
    most: u64,
) -> Result<(Vec<Span>, u64), app_core::clickhouse::Error> {
    #[derive(Deserialize)]
    struct Minute {
        minute: i64,
        events: u64,
    }
    let columns = "toUnixTimestamp(toStartOfMinute(created_at)) AS minute, count() AS events";
    let sql = format!(
        "{} GROUP BY minute ORDER BY minute",
        select(columns, chosen)
    );
    let statement = ask(context, export, chosen, (from, to), sql);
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

fn ask<'a>(
    context: &'a Context,
    export: &Export,
    chosen: &Chosen,
    (from, to): Span,
    sql: String,
) -> Statement<'a> {
    let mut statement = context.clickhouse_read.statement(sql);
    let params = chosen.0.iter().flat_map(|(_, params)| &params.0);
    for (index, param) in params.enumerate() {
        let name = format!("p{index}");
        statement = match &param.value {
            ParamValue::Text(text) => statement.param(&name, text),
            ParamValue::List(list) => statement.param_array(&name, list),
        };
    }
    statement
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
/// follow each other in one. `finished` gets the names of the files that are whole.
pub async fn write(
    context: &Context,
    export: &Export,
    (from, to): Span,
    part_rows: u64,
    stop: &CancellationToken,
    finished: &mut Vec<String>,
) -> Result<Written, String> {
    let credentials = Credentials::open(&context.secrets, export)?;
    let store = store(context, export, &credentials)?;
    let name = file_name(export, from, to);
    let team = context.teams.by_id(export.team_id).await;
    let team = team
        .ok()
        .flatten()
        .ok_or("The project cannot be read now. It is tried again.")?;
    let chosen = Chosen::new(context, team, &export.filters, (from, to)).await;
    let chosen = &chosen.map_err(|error| format!("The filters do not work: {error}"))?;
    let parts = parts(context, export, chosen, (from, to), part_rows);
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
            bytes += write_file(context, export, chosen, &store, &name, &[*part], stop).await?;
            finished.push(name);
        }
        if parts.len() > 1 {
            file = format!("{name} and {} more", parts.len() - 1);
        }
    } else {
        bytes = write_file(context, export, chosen, &store, &name, &parts, stop).await?;
        finished.push(name);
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
    chosen: &Chosen,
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
    let filled = stop.run_until_cancelled(async {
        let bytes = fill(context, export, chosen, &mut upload, parts).await?;
        // Until all parts have arrived. `finish` waits for them too, but cannot be stopped.
        let room = upload.wait_for_capacity(1).await;
        room.map_err(|error| describe(&error))?;
        Ok::<u64, String>(bytes)
    });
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
    chosen: &Chosen,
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
        select(columns, chosen)
    );
    let compression = export.compression();
    let broken = |_| "The file cannot be compressed.".to_owned();
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    let mut bytes = 0;
    for part in parts {
        let statement = ask(context, export, chosen, *part, sql.clone());
        let statement = match is_parquet {
            true => statement
                .setting("output_format_parquet_string_as_string", 1)
                .setting("output_format_parquet_row_group_size_bytes", 64 << 20)
                .setting("output_format_parquet_compression_method", compression),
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
            let data = if is_parquet || compression == "none" {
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
    if !is_parquet && compression != "none" {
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
