//! For those who run the installation: one page with its state, and numbers for Prometheus.
//! Jobs have their own endpoints, in `app_jobs`.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use app_capture::disk_log::Level;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::geoip::GeoIpStatus;
use axum::extract::State;
use axum::http::{HeaderMap, header};
use axum::response::IntoResponse;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::disk::ServerLog;

/// The page must also work while a database does not.
const PATIENCE: Duration = Duration::from_secs(5);

pub fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new()
        .routes(routes!(status))
        .route("/_metrics", axum::routing::get(metrics))
}

#[derive(Debug, Serialize, ToSchema)]
struct InstanceStatus {
    version: &'static str,
    web_version: &'static str,
    postgres: DatabaseStatus,
    clickhouse: DatabaseStatus,
    /// The log on disk that events and recordings wait in.
    log: Vec<LogStatus>,
    /// Why the log refuses everything until the server is started again.
    log_failure: Option<String>,
    ingestion: app_ingest::Metrics,
    /// Files with events that cannot be read, if there are any. Somebody should keep a copy.
    unreadable: Option<app_ingest::Unreadable>,
    recordings: Option<RecordingStatus>,
    persons: PersonStatus,
    disks: Vec<Disk>,
    /// The largest tables of both databases.
    tables: Vec<Table>,
    can_send_mail: bool,
    places: Places,
    /// Where files are kept: `disk` or `s3`.
    files_in: &'static str,
}

/// Which file says where an address is, for the countries and cities of new events.
#[derive(Debug, Serialize, ToSchema)]
struct Places {
    /// Such as `DBIP-City-Lite`, or null.
    database: Option<String>,
    /// When it was made, in seconds since 1970.
    made_at: Option<u64>,
    /// It came with the server, and is not from `GEOIP_DATABASE`.
    is_built_in: bool,
    /// What somebody has to do about it, if anything.
    warning: Option<String>,
}

impl From<GeoIpStatus> for Places {
    fn from(status: GeoIpStatus) -> Self {
        Self {
            warning: status.warning(),
            database: status.database,
            made_at: status.made_at,
            is_built_in: status.is_built_in,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
struct DatabaseStatus {
    /// Null if it does not answer.
    version: Option<String>,
    size_bytes: Option<u64>,
}

#[derive(Debug, Serialize, ToSchema)]
struct LogStatus {
    /// `events` or `replay`.
    stream: &'static str,
    /// `ok`, `warning`, `critical` or `full`.
    level: &'static str,
    size_bytes: u64,
    /// Not yet read by everyone who has to.
    waiting_bytes: u64,
    room_bytes: u64,
    oldest_seconds: Option<u64>,
    consumers: Vec<LogConsumer>,
    problems: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct LogConsumer {
    name: String,
    lag_records: u64,
    lag_seconds: u64,
}

#[derive(Debug, Serialize, ToSchema)]
struct RecordingStatus {
    lag_records: u64,
    lag_seconds: f64,
    stored_bytes: u64,
    errors: u64,
}

/// Changes of persons that ClickHouse does not have yet.
#[derive(Debug, Serialize, ToSchema)]
struct PersonStatus {
    waiting_rows: u64,
    lag_seconds: u64,
    failures: u64,
}

#[derive(Debug, Serialize, ToSchema)]
struct Disk {
    /// `data` for the directory of the server, or the name in ClickHouse.
    name: String,
    free_bytes: u64,
    total_bytes: u64,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct Table {
    /// `postgres` or `clickhouse`.
    #[serde(default)]
    database: String,
    name: String,
    rows: u64,
    size_bytes: u64,
}

#[cfg(unix)]
fn disk(path: &Path) -> Option<(u64, u64)> {
    let found = rustix::fs::statvfs(path).ok()?;
    Some((
        found.f_bavail * found.f_frsize,
        found.f_blocks * found.f_frsize,
    ))
}

#[cfg(not(unix))]
fn disk(_path: &Path) -> Option<(u64, u64)> {
    None
}

fn level(level: Level) -> &'static str {
    match level {
        Level::Ok => "ok",
        Level::Warning => "warning",
        Level::Critical => "critical",
        Level::Full => "full",
    }
}

/// What a query says, or nothing if it fails or takes too long.
async fn soon<T, E>(work: impl Future<Output = Result<T, E>>) -> Option<T> {
    tokio::time::timeout(PATIENCE, work).await.ok()?.ok()
}

async fn clickhouse_rows<T: serde::de::DeserializeOwned>(context: &Context, sql: &str) -> Vec<T> {
    let query = context.clickhouse.statement(sql).timeout(PATIENCE);
    // Its 64-bit numbers come as text otherwise.
    let query = query.setting("output_format_json_quote_64bit_integers", 0);
    soon(query.rows()).await.unwrap_or_default()
}

type Databases = (DatabaseStatus, DatabaseStatus, Vec<Table>, Vec<Disk>);

async fn databases(context: &Context) -> Databases {
    let pool = &context.postgres;
    let postgres = async {
        let about: Option<(String, i64)> = soon(
            sqlx::query_as(
                "SELECT current_setting('server_version'), pg_database_size(current_database())",
            )
            .fetch_one(pool),
        )
        .await;
        let tables: Vec<(String, i64, i64)> = soon(
            sqlx::query_as(
                "SELECT relname::text, greatest(reltuples, 0)::bigint, pg_total_relation_size(oid)
                 FROM pg_class
                 WHERE relkind = 'r' AND relnamespace = current_schema()::regnamespace
                 ORDER BY 3 DESC LIMIT 10",
            )
            .fetch_all(pool),
        )
        .await
        .unwrap_or_default();
        (about, tables)
    };
    let clickhouse = async {
        let version = context.clickhouse.statement("SELECT version()");
        let version = soon(version.timeout(PATIENCE).execute()).await;
        let tables: Vec<Table> = clickhouse_rows(
            context,
            "SELECT table AS name, sum(rows) AS rows,
                 sum(bytes_on_disk) AS size_bytes
             FROM system.parts WHERE active AND database = currentDatabase()
             GROUP BY table ORDER BY size_bytes DESC",
        )
        .await;
        let disks: Vec<Value> = clickhouse_rows(
            context,
            "SELECT name, free_space AS free, total_space AS total FROM system.disks",
        )
        .await;
        (version, tables, disks)
    };
    let ((about, postgres_tables), (version, clickhouse_tables, disks)) =
        tokio::join!(postgres, clickhouse);
    let (postgres_version, size) = about.unzip();
    let unsigned = |number: i64| u64::try_from(number).unwrap_or(0);
    let postgres = DatabaseStatus {
        version: postgres_version,
        size_bytes: size.map(unsigned),
    };
    let clickhouse = DatabaseStatus {
        size_bytes: version
            .is_some()
            .then(|| clickhouse_tables.iter().map(|table| table.size_bytes).sum()),
        version: version.map(|text| String::from_utf8_lossy(&text).trim().to_owned()),
    };
    let mut tables: Vec<_> = clickhouse_tables
        .into_iter()
        .take(10)
        .map(|table| Table {
            database: "clickhouse".into(),
            ..table
        })
        .collect();
    tables.extend(postgres_tables.into_iter().map(|(name, rows, size)| Table {
        database: "postgres".into(),
        name,
        rows: unsigned(rows),
        size_bytes: unsigned(size),
    }));
    let disks = disks.iter().map(|disk| Disk {
        name: format!("ClickHouse, {}", disk["name"].as_str().unwrap_or_default()),
        free_bytes: disk["free"].as_u64().unwrap_or(0),
        total_bytes: disk["total"].as_u64().unwrap_or(0),
    });
    (postgres, clickhouse, tables, disks.collect())
}

async fn unreadable(context: &Context) -> Option<app_ingest::Unreadable> {
    let data_dir = context.config.data_dir.clone();
    let look = tokio::task::spawn_blocking(move || app_ingest::unreadable(&data_dir));
    look.await.ok()?.unwrap_or_else(|error| {
        tracing::warn!(kind = %error.kind(), "cannot look for unreadable events");
        None
    })
}

/// Versions, sizes, and how far everything is behind.
#[utoipa::path(get, path = "/api/instance/status", operation_id = "getInstanceStatus",
    responses((status = 200, body = InstanceStatus), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody)))]
async fn status(
    State(context): State<Context>,
    log: Option<Extension<Arc<ServerLog>>>,
    headers: HeaderMap,
) -> Result<Json<InstanceStatus>, ApiError> {
    context.auth.instance_admin(&headers, false).await?;
    let ((postgres, clickhouse, tables, mut disks), ingestion, recordings) = tokio::join!(
        databases(&context),
        app_ingest::metrics(&*context.log),
        app_replay::metrics(&context),
    );
    if let Some((free_bytes, total_bytes)) = disk(&context.config.data_dir) {
        let name = "data".into();
        disks.insert(
            0,
            Disk {
                name,
                free_bytes,
                total_bytes,
            },
        );
    }
    let log_failure = log.as_ref().and_then(|log| log.refusal());
    let log = log.and_then(|Extension(log)| log.metrics());
    let seconds = |time: Option<Duration>| time.map_or(0, |time| time.as_secs());
    let streams = log.iter().flat_map(|log| &log.streams);
    let streams = streams.map(|stream| LogStatus {
        stream: stream.stream.name(),
        level: level(stream.level),
        size_bytes: stream.size_bytes,
        waiting_bytes: stream.size_bytes.saturating_sub(stream.consumed_bytes),
        room_bytes: stream.room_bytes,
        oldest_seconds: stream.oldest_record_age.map(|age| age.as_secs()),
        consumers: stream
            .consumers
            .iter()
            .map(|consumer| LogConsumer {
                name: consumer.name.clone(),
                lag_records: consumer.lag_records,
                lag_seconds: seconds(consumer.lag_age),
            })
            .collect(),
        problems: stream.problems.clone(),
    });
    let persons = app_persons::metrics();
    Ok(Json(InstanceStatus {
        version: env!("CARGO_PKG_VERSION"),
        web_version: crate::web::VERSION,
        postgres,
        clickhouse,
        log: streams.collect(),
        log_failure,
        ingestion,
        unreadable: unreadable(&context).await,
        recordings: recordings.ok().map(|recordings| RecordingStatus {
            lag_records: recordings.lag_records,
            lag_seconds: recordings.lag_seconds,
            stored_bytes: recordings.stored_bytes,
            errors: recordings.errors,
        }),
        persons: PersonStatus {
            waiting_rows: persons.rows(),
            lag_seconds: persons.lag_seconds(),
            failures: persons.failures(),
        },
        disks,
        tables,
        can_send_mail: context.config.email.is_some(),
        places: context.geoip.status().into(),
        files_in: if context.config.s3.is_some() {
            "s3"
        } else {
            "disk"
        },
    }))
}

/// Text in the format of Prometheus.
#[derive(Default)]
struct Text(String);

impl Text {
    fn add(&mut self, name: &str, labels: &[(&str, &str)], value: f64) {
        let kind = if name.ends_with("_total") {
            "counter"
        } else {
            "gauge"
        };
        // Once for each name: those with the same one follow each other.
        let head = format!("# TYPE {name} {kind}\n");
        if !self.0.contains(&head) {
            self.0 += &head;
        }
        let labels: Vec<_> = labels
            .iter()
            .map(|(name, value)| {
                let value = value
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('\n', " ");
                format!("{name}=\"{value}\"")
            })
            .collect();
        let labels = match labels.is_empty() {
            true => String::new(),
            false => format!("{{{}}}", labels.join(",")),
        };
        let _ = writeln!(self.0, "{name}{labels} {value}");
    }

    /// Every number of a module, by the names of its fields. Maps become labels. Fields
    /// that go up and down are named in `gauges`.
    fn object(&mut self, prefix: &str, value: &Value, gauges: &[&str]) {
        for (field, value) in value.as_object().into_iter().flatten() {
            let is_gauge = gauges.contains(&field.as_str());
            let name = match is_gauge {
                true => format!("{prefix}_{field}"),
                false => format!("{prefix}_{field}_total"),
            };
            match value {
                Value::Number(number) => self.add(&name, &[], number.as_f64().unwrap_or(0.0)),
                Value::Object(parts) => {
                    for (reason, count) in parts {
                        if let Some(count) = count.as_f64() {
                            self.add(&name, &[("reason", reason)], count);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn log_metrics(text: &mut Text, log: &ServerLog) {
    let is_down = f64::from(u8::from(log.refusal().is_some()));
    text.add("log_refuses_writes", &[], is_down);
    let Some(log) = log.metrics() else { return };
    type Read = fn(&app_capture::disk_log::StreamMetrics) -> f64;
    let numbers: [(&str, Read); 14] = [
        ("log_level", |s| f64::from(s.level as u8)),
        ("log_size_bytes", |s| s.size_bytes as f64),
        ("log_consumed_bytes", |s| s.consumed_bytes as f64),
        ("log_room_bytes", |s| s.room_bytes as f64),
        ("log_queued_bytes", |s| s.queued_bytes as f64),
        ("log_problems", |s| s.problems.len() as f64),
        ("log_appended_records_total", |s| s.appended_records as f64),
        ("log_appended_bytes_total", |s| s.appended_bytes as f64),
        ("log_rejected_appends_total", |s| s.rejected_appends as f64),
        ("log_failed_appends_total", |s| s.failed_appends as f64),
        ("log_lost_records_total", |s| s.lost_records as f64),
        ("log_deleted_early_total", |s| s.deleted_early as f64),
        ("log_syncs_total", |s| s.fsync.count as f64),
        ("log_sync_seconds_total", |s| s.fsync.sum.as_secs_f64()),
    ];
    for (name, read) in numbers {
        for stream in &log.streams {
            text.add(name, &[("stream", stream.stream.name())], read(stream));
        }
    }
    for name in ["log_lag_records", "log_lag_seconds"] {
        for stream in &log.streams {
            for consumer in &stream.consumers {
                let labels = [
                    ("stream", stream.stream.name()),
                    ("consumer", &*consumer.name),
                ];
                let value = match name {
                    "log_lag_records" => consumer.lag_records as f64,
                    _ => consumer.lag_age.map_or(0.0, |age| age.as_secs_f64()),
                };
                text.add(name, &labels, value);
            }
        }
    }
}

fn ingest_metrics(text: &mut Text, metrics: &app_ingest::Metrics) {
    let gauges = [
        "events_parked",
        "exceptions_waiting",
        "exceptions_waiting_seconds",
        "inserts_without_sessions",
        "last_batch_events",
        "last_batch_bytes",
        "last_batch_ms",
    ];
    let numbers = serde_json::to_value(metrics).unwrap_or_default();
    let Value::Object(mut numbers) = numbers else {
        return;
    };
    // These have their own shapes.
    for name in ["ingest", "mirror_events", "mirror_replay", "stopped"] {
        numbers.remove(name);
    }
    text.object("ingest", &Value::Object(numbers), &gauges);
    text.add("ingest_lag_records", &[], metrics.ingest.records as f64);
    text.add("ingest_lag_seconds", &[], metrics.ingest.seconds as f64);
    for part in ["ingest", "mirror_events", "mirror_replay"] {
        let is_stopped = metrics.stopped.contains_key(part);
        text.add(
            "ingest_stopped",
            &[("part", part)],
            f64::from(u8::from(is_stopped)),
        );
    }
    let mirrors = [
        ("events", &metrics.mirror_events),
        ("replay", &metrics.mirror_replay),
    ];
    type Read = fn(&app_ingest::Mirror) -> u64;
    let numbers: [(&str, Read); 5] = [
        ("mirror_lag_records", |mirror| mirror.backlog.records),
        ("mirror_lag_seconds", |mirror| mirror.backlog.seconds),
        ("mirror_sent_total", |mirror| mirror.sent),
        ("mirror_refused_total", |mirror| mirror.refused),
        ("mirror_given_up_total", |mirror| mirror.given_up),
    ];
    for (name, read) in numbers {
        for (stream, mirror) in &mirrors {
            if let Some(mirror) = mirror {
                text.add(name, &[("stream", stream)], read(mirror) as f64);
            }
        }
    }
}

/// The numbers of all modules. Needs a personal API key of an instance admin, with the
/// scope `*`, as `Authorization: Bearer <key>`.
async fn metrics(
    State(context): State<Context>,
    log: Option<Extension<Arc<ServerLog>>>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    if !headers.contains_key(header::AUTHORIZATION) {
        return Err(ApiError::NotAuthenticated);
    }
    context.auth.instance_admin(&headers, false).await?;
    let mut text = Text::default();
    text.add(
        "server_info",
        &[("version", env!("CARGO_PKG_VERSION"))],
        1.0,
    );
    if let Some(Extension(log)) = log {
        log_metrics(&mut text, &log);
    }
    let waiting = soon(
        sqlx::query_as::<_, (String, i64, f64)>(
            "SELECT kind, count(*),
                 greatest(extract(epoch FROM now() - min(run_at)), 0)::float8
             FROM jobs WHERE state = 'ready' GROUP BY kind ORDER BY kind",
        )
        .fetch_all(&context.postgres),
    );
    let messages = soon(
        sqlx::query_as::<_, (String, i64)>(
            "SELECT state, count(*) FROM outgoing_messages
             WHERE created_at > now() - interval '1 day' GROUP BY state ORDER BY state",
        )
        .fetch_all(&context.postgres),
    );
    let (ingest, replay, waiting, messages) = tokio::join!(
        app_ingest::metrics(&*context.log),
        app_replay::metrics(&context),
        waiting,
        messages,
    );
    ingest_metrics(&mut text, &ingest);
    let unreadable = unreadable(&context).await;
    let (files, bytes) = unreadable.map_or((0, 0), |found| (found.files, found.bytes));
    text.add("ingest_unreadable_files", &[], files as f64);
    text.add("ingest_unreadable_bytes", &[], bytes as f64);
    if let Ok(replay) = replay {
        let gauges = ["lag_records", "lag_seconds", "files_without_rows"];
        let replay = serde_json::to_value(replay).unwrap_or_default();
        text.object("replay", &replay, &gauges);
    }
    let destinations = serde_json::to_value(app_destinations::metrics()).unwrap_or_default();
    text.object("destinations", &destinations, &[]);
    let persons = app_persons::metrics();
    text.add("persons_outbox_rows", &[], persons.rows() as f64);
    text.add(
        "persons_outbox_lag_seconds",
        &[],
        persons.lag_seconds() as f64,
    );
    text.add("persons_outbox_sent_total", &[], persons.sent() as f64);
    text.add(
        "persons_outbox_failures_total",
        &[],
        persons.failures() as f64,
    );
    text.add("postgres_up", &[], f64::from(u8::from(waiting.is_some())));
    let waiting = waiting.unwrap_or_default();
    for (kind, count, _) in &waiting {
        text.add("jobs_waiting", &[("kind", kind)], *count as f64);
    }
    for (kind, _, late) in &waiting {
        text.add("jobs_late_seconds", &[("kind", kind)], *late);
    }
    for (state, count) in messages.unwrap_or_default() {
        text.add(
            "alerts_messages_last_day",
            &[("state", &state)],
            count as f64,
        );
    }
    if let Some((free, total)) = disk(&context.config.data_dir) {
        text.add("disk_free_bytes", &[], free as f64);
        text.add("disk_total_bytes", &[], total as f64);
    }
    let mut text = text.0;
    text += &app_jobs::metrics().prometheus();
    text += &app_flags::store::store().old_definitions().prometheus();
    let kind = "text/plain; version=0.0.4; charset=utf-8";
    let headers = [
        (header::CONTENT_TYPE, kind),
        (header::CACHE_CONTROL, "no-store"),
    ];
    Ok((headers, text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_become_text() {
        let mut text = Text::default();
        let numbers = json!({"lag": 2, "errors": {"a\"b": 1, "c": 2}, "stored": 5, "x": null});
        text.object("part", &numbers, &["lag"]);
        assert_eq!(
            text.0,
            "# TYPE part_errors_total counter\npart_errors_total{reason=\"a\\\"b\"} 1\n\
             part_errors_total{reason=\"c\"} 2\n# TYPE part_lag gauge\npart_lag 2\n\
             # TYPE part_stored_total counter\npart_stored_total 5\n"
        );
    }
}
