//! Reads from the ClickHouse of the source.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use app_core::clickhouse::{self, ClickHouse};
use app_core::config::Hidden;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::gate::Load;
use super::{Gate, SourceError, reads, without_values};
use crate::config::{ClickHouseConfig, Limits};
use crate::secret::Redactor;

const SERVER: &str = "ClickHouse";
const ATTEMPTS: u32 = 3;
/// When it has no memory left, which merges and the queries of others need too. The waits
/// between them are a minute together.
const ATTEMPTS_WHEN_FULL: u32 = 6;

/// Every query runs with `readonly = 2`, a low priority and limits for threads,
/// memory, time and result size. The client stays private, so nothing else can be
/// sent. One query runs at a time.
#[derive(Clone)]
pub struct ReadOnlyClickHouse(Arc<Inner>);

struct Inner {
    client: ClickHouse,
    database: String,
    gate: Gate,
    redactor: Redactor,
    limits: Limits,
    /// Settings that this version knows.
    known: BTreeSet<String>,
    one_at_a_time: tokio::sync::Mutex<()>,
    /// It had no memory left for a minute, and has not answered since.
    is_full: AtomicBool,
}

/// One `SELECT` without `FORMAT`. Values go in as `{name:Type}`.
#[must_use]
pub struct ChQuery<'a> {
    source: &'a ReadOnlyClickHouse,
    sql: String,
    params: Vec<(String, String)>,
    arrays: Vec<(String, Vec<String>)>,
    settings: Vec<(&'static str, String)>,
    rows: u64,
    bytes: u64,
    time: Duration,
}

/// Settings that not every version has.
const OPTIONAL: [&str; 8] = [
    // A sort or aggregation that is too large must fail. Otherwise it would write
    // temporary files to the disk of the source.
    "max_bytes_before_external_group_by",
    "max_bytes_before_external_sort",
    "max_bytes_ratio_before_external_group_by",
    "max_bytes_ratio_before_external_sort",
    "output_format_json_quote_64bit_integers",
    "output_format_json_quote_denormals",
    "log_comment",
    "optimize_aggregation_in_order",
];

impl ReadOnlyClickHouse {
    pub(super) async fn connect(
        config: &ClickHouseConfig,
        limits: &Limits,
        gate: Gate,
        redactor: Redactor,
    ) -> Result<Self, SourceError> {
        let client = ClickHouse::new(clickhouse::Config {
            url: config.url.clone(),
            database: config.database.clone(),
            user: config.user.clone(),
            password: Hidden(config.password.expose().into()),
            read_only: true,
        })
        .map_err(|error| convert(&redactor, &error))?;
        let mut inner = Inner {
            client,
            database: config.database.clone(),
            gate,
            redactor,
            limits: limits.clone(),
            known: BTreeSet::new(),
            one_at_a_time: tokio::sync::Mutex::new(()),
            is_full: AtomicBool::new(false),
        };
        #[derive(Deserialize)]
        struct Name {
            name: String,
        }
        let known = inner
            .client
            .statement("SELECT name FROM system.settings WHERE has({names:Array(String)}, name)")
            .param_array("names", OPTIONAL)
            .setting("buffer_size", SMALL)
            .timeout(Duration::from_secs(20))
            .rows::<Name>();
        let known = inner
            .gate
            .run(async {
                known
                    .await
                    .map_err(|error| convert(&inner.redactor, &error))
            })
            .await?;
        inner.known = known.into_iter().map(|row| row.name).collect();
        Ok(Self(Arc::new(inner)))
    }

    pub fn database(&self) -> &str {
        &self.0.database
    }

    pub fn query(&self, sql: impl Into<String>) -> ChQuery<'_> {
        ChQuery {
            source: self,
            sql: sql.into(),
            params: Vec::new(),
            arrays: Vec::new(),
            settings: Vec::new(),
            rows: 1_000_000,
            bytes: 1 << 30,
            time: self.0.limits.query_time,
        }
    }

    /// The rights of this login, as ClickHouse prints them. With those of its roles
    /// if the server can tell.
    pub async fn grants(&self) -> Result<Vec<String>, SourceError> {
        let inner = &self.0;
        let mut last = None;
        for sql in ["SHOW GRANTS FINAL", "SHOW GRANTS"] {
            inner.gate.wait().await?;
            let request = inner
                .client
                .statement(sql)
                .setting("buffer_size", SMALL)
                .timeout(Duration::from_secs(20))
                .rows::<BTreeMap<String, String>>();
            let request = async {
                request
                    .await
                    .map_err(|error| convert(&inner.redactor, &error))
            };
            match inner.gate.run(request).await {
                Ok(rows) => {
                    return Ok(rows.into_iter().flat_map(BTreeMap::into_values).collect());
                }
                Err(error @ (SourceError::Refused { .. } | SourceError::Answer { .. })) => {
                    last = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        Err(last.unwrap_or(SourceError::NotARead))
    }

    pub(super) fn probe(&self) -> Probe {
        Probe(self.0.client.clone())
    }
}

/// Answers up to this size stay in memory, for requests that return a few lines.
const SMALL: u32 = 1 << 20;

/// Reads the load, without the gate.
#[derive(Clone)]
pub(super) struct Probe(ClickHouse);

impl Probe {
    /// None if this server does not tell.
    pub(super) async fn load(&self) -> Option<Load> {
        #[derive(Deserialize)]
        struct Row {
            load: Option<f64>,
            cores: f64,
            memory: Option<f64>,
            merges: f64,
        }
        let sql = "SELECT (SELECT max(value) FROM system.asynchronous_metrics \
             WHERE metric = 'LoadAverage1') AS load, \
             (SELECT toFloat64(countIf(match(metric, '^OSIdleTimeCPU[0-9]+$'))) \
              FROM system.asynchronous_metrics) AS cores, \
             (SELECT max(value) FROM system.asynchronous_metrics \
              WHERE metric = 'OSMemoryAvailable') AS memory, \
             (SELECT toFloat64(sum(value)) FROM system.metrics WHERE metric = 'Merge') AS merges";
        let query = self.0.statement(sql).setting("buffer_size", SMALL);
        let rows = query.timeout(Duration::from_secs(10)).rows::<Row>().await;
        let row = rows.ok()?.pop()?;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Some(Load {
            per_core: row
                .load
                .filter(|load| *load > 0.0 && row.cores > 0.0)
                .map(|load| load / row.cores),
            // The maximum of no rows is 0.
            free_memory: row
                .memory
                .filter(|size| *size > 0.0)
                .map(|size| size as u64),
            merges: row.merges as u64,
        })
    }
}

/// `SYNTAX_ERROR` from `... (SYNTAX_ERROR) (version 26.3)`.
fn error_name(message: &str) -> Option<&str> {
    let mut parts = message.split(['(', ')']);
    parts.find(|part| {
        let name = |byte: u8| byte.is_ascii_uppercase() || byte == b'_' || byte.is_ascii_digit();
        part.len() > 3 && part.contains('_') && part.bytes().all(name)
    })
}

fn convert(redactor: &Redactor, error: &clickhouse::Error) -> SourceError {
    let server = SERVER.to_owned();
    match error {
        clickhouse::Error::Rejected { code, message } => match code {
            159 | 160 | 209 => SourceError::TimedOut { server },
            // Of the whole server. The words around it differ by version.
            241 if message.contains("(total)") => SourceError::Full { server },
            // Limits for rows, bytes and memory.
            158 | 191 | 241 | 307 | 396 => SourceError::TooLarge { server },
            164 => SourceError::Refused {
                server,
                code: code.to_string(),
                detail: "this user may not set limits for its queries; use a profile with \
                         readonly = 2 instead of 1"
                    .into(),
            },
            _ => SourceError::Refused {
                server,
                code: code.to_string(),
                detail: match code {
                    // Unknown column, table or database, and missing rights: the
                    // message names what is missing.
                    47 | 60 | 81 | 497 => without_values(redactor, message, true),
                    // Others can quote data, so only their name is safe.
                    _ => error_name(message).unwrap_or("no details").to_owned(),
                },
            },
        },
        clickhouse::Error::Unreachable(detail) => SourceError::Unreachable {
            server,
            detail: without_values(redactor, detail, false),
        },
        // A mistake in this program: a list was not split.
        clickhouse::Error::TooLarge => SourceError::Answer {
            server,
            detail: "the parameters are too large".into(),
        },
        // Nothing is ever deleted there.
        clickhouse::Error::NotDeleted => SourceError::Answer {
            server,
            detail: error.to_string(),
        },
        clickhouse::Error::Result(error) => SourceError::Answer {
            server,
            detail: format!("{:?} at column {}", error.classify(), error.column()),
        },
    }
}

impl ChQuery<'_> {
    pub fn param(mut self, name: &str, value: impl ToString) -> Self {
        self.params.push((name.into(), value.to_string()));
        self
    }

    /// For `Array(String)` and `Array(UUID)`. Up to 1,000 values.
    pub fn param_array(
        mut self,
        name: &str,
        values: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        let values = values.into_iter().map(Into::into).collect();
        self.arrays.push((name.into(), values));
        self
    }

    /// Settings of the limits and `readonly` cannot be changed here.
    pub fn setting(mut self, name: &'static str, value: impl ToString) -> Self {
        self.settings.push((name, value.to_string()));
        self
    }

    /// The query fails if it returns more rows. The default is a million.
    pub fn max_rows(mut self, rows: u64) -> Self {
        self.rows = rows;
        self
    }

    /// The query fails if its result is larger. The default is 1 GB.
    pub fn max_bytes(mut self, bytes: u64) -> Self {
        self.bytes = bytes;
        self
    }

    pub fn time(mut self, time: Duration) -> Self {
        self.time = time.min(self.time);
        self
    }

    pub async fn all<T: DeserializeOwned>(self) -> Result<Vec<T>, SourceError> {
        let inner = &self.source.0;
        if !reads(&self.sql) {
            return Err(SourceError::NotARead);
        }
        let mut attempt = 1;
        loop {
            inner.gate.wait().await?;
            let turn = inner
                .gate
                .run(async { Ok(inner.one_at_a_time.lock().await) })
                .await?;
            let request = self.statement().execute();
            let request = async {
                request
                    .await
                    .map_err(|error| convert(&inner.redactor, &error))
            };
            match inner.gate.run(request).await {
                // Reading again is harmless.
                Err(SourceError::Unreachable { .. }) if attempt < ATTEMPTS => {}
                // After a minute without success the next ones do not wait again.
                Err(SourceError::Full { .. })
                    if attempt < ATTEMPTS_WHEN_FULL && !inner.is_full.load(Relaxed) => {}
                result => {
                    let is_full = matches!(result, Err(SourceError::Full { .. }));
                    inner.is_full.store(is_full, Relaxed);
                    let body = result?;
                    inner.gate.pay(body.len() as u64).await?;
                    let lines = body.split(|&byte| byte == b'\n');
                    let rows = lines.filter(|line| !line.is_empty()).map(|line| {
                        serde_json::from_slice(line)
                            .map_err(|error| convert(&inner.redactor, &error.into()))
                    });
                    return rows.collect();
                }
            }
            drop(turn);
            let nap = async {
                tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
                Ok(())
            };
            inner.gate.run(nap).await?;
            attempt += 1;
        }
    }

    pub async fn one<T: DeserializeOwned>(self) -> Result<T, SourceError> {
        let mut rows = self.all().await?;
        rows.pop().ok_or_else(|| SourceError::Answer {
            server: SERVER.into(),
            detail: "no row".into(),
        })
    }

    fn statement(&self) -> clickhouse::Statement<'_> {
        let inner = &self.source.0;
        let limits = &inner.limits;
        let mut statement = inner
            .client
            .statement(format!("{}\nFORMAT JSONEachRow", self.sql));
        for (name, value) in &self.params {
            statement = statement.param(name, value);
        }
        for (name, values) in &self.arrays {
            statement = statement.param_array(name, values);
        }
        for (name, value) in [
            ("max_threads", u64::from(limits.max_threads)),
            ("max_memory_usage", limits.max_memory_bytes),
            ("max_execution_time", self.time.as_secs().max(1)),
            ("max_result_rows", self.rows),
            ("max_result_bytes", self.bytes),
            // The answer is held back until it is whole. Beyond this size that happens on
            // the disk of the source, and without it always.
            ("buffer_size", limits.max_memory_bytes),
            ("priority", 10),
            // Reads one shard only if that shard has everything, and fails if it
            // is not there.
            ("skip_unavailable_shards", 0),
        ] {
            statement = statement.setting(name, value);
        }
        for (name, value) in [
            ("max_bytes_before_external_group_by", "0"),
            ("max_bytes_before_external_sort", "0"),
            ("max_bytes_ratio_before_external_group_by", "0"),
            ("max_bytes_ratio_before_external_sort", "0"),
            ("output_format_json_quote_64bit_integers", "0"),
            ("output_format_json_quote_denormals", "0"),
            ("log_comment", "migrate (read only)"),
        ] {
            if inner.known.contains(name) {
                statement = statement.setting(name, value);
            }
        }
        for (name, value) in &self.settings {
            if !OPTIONAL.contains(name) || inner.known.contains(*name) {
                statement = statement.setting(name, value);
            }
        }
        statement
            .setting("timeout_overflow_mode", "throw")
            .setting("result_overflow_mode", "throw")
            // A little longer than the server's own limit.
            .timeout(self.time + Duration::from_secs(15))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_util::sync::CancellationToken;
    use wiremock::matchers::body_string_contains;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// Others can fill a server for a moment, which must not end a command of an hour.
    #[tokio::test]
    async fn waits_for_a_server_without_memory_but_not_after_its_own_limit() {
        let server = MockServer::start().await;
        let answer = |sql: &str, status, text: &str| {
            Mock::given(body_string_contains(sql)).respond_with(
                ResponseTemplate::new(status)
                    .insert_header("X-ClickHouse-Exception-Code", "241")
                    .set_body_string(text),
            )
        };
        let full = "Code: 241. DB::Exception: (total) memory limit exceeded: would use 1.4 GiB";
        answer("'busy'", 500, full)
            .up_to_n_times(2)
            .expect(2)
            .mount(&server)
            .await;
        answer("'large'", 500, "Query memory limit exceeded: 1 GiB")
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(body_string_contains("'busy'"))
            .respond_with(ResponseTemplate::new(200).set_body_string("{\"n\":1}\n"))
            .mount(&server)
            .await;
        Mock::given(body_string_contains("system.settings"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        let config = ClickHouseConfig {
            url: server.uri(),
            user: "reader".into(),
            password: crate::secret::Secret::new("password"),
            database: "posthog".into(),
        };
        let limits = Limits::default();
        let gate = Gate::new(limits.clone(), CancellationToken::new(), |_| {});
        let source = ReadOnlyClickHouse::connect(&config, &limits, gate, Redactor::new([]));
        let source = source.await.unwrap();
        #[derive(Deserialize)]
        struct Row {
            n: u8,
        }
        let row = source.query("SELECT 'busy'").one::<Row>().await.unwrap();
        assert_eq!(row.n, 1);
        let large = source.query("SELECT 'large'").one::<Row>().await;
        assert!(matches!(large, Err(SourceError::TooLarge { .. })));

        // It was full for a minute already.
        answer("'still'", 500, full).expect(1).mount(&server).await;
        source.0.is_full.store(true, Relaxed);
        let still = source.query("SELECT 'still'").one::<Row>().await;
        let Err(still) = still else {
            panic!("not full")
        };
        assert!(matches!(still, SourceError::Full { .. }));
        // So `check` says that the question is open.
        assert!(still.is_limit() && !still.is_fatal());
        source.query("SELECT 'busy'").one::<Row>().await.unwrap();
        assert!(!source.0.is_full.load(Relaxed));
    }
}
