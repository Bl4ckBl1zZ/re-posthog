//! Reads from the Postgres databases of the source.

use std::sync::Arc;
use std::time::Duration;

use futures::TryStreamExt as _;
use sqlx::postgres::{PgArguments, PgConnectOptions, PgPoolOptions, PgRow};
use sqlx::{
    Arguments as _, AssertSqlSafe, ConnectOptions as _, Connection as _, FromRow, PgPool, Postgres,
    Row as _,
};

use super::{Gate, SourceError, reads, without_values};
use crate::config::Limits;
use crate::secret::{Redactor, Secret};

/// No answer is larger than this. Whoever expects more reads in pages.
const LARGEST_ANSWER: u64 = 256 << 20;

/// Each query runs in its own `READ ONLY` transaction with limits for time and
/// locks. The pool stays private, so nothing else can be sent.
#[derive(Clone)]
pub struct ReadOnlyPostgres {
    inner: Arc<Inner>,
    /// Such as 150012.
    version: i32,
}

struct Inner {
    pool: PgPool,
    name: &'static str,
    gate: Gate,
    redactor: Redactor,
    query_time: Duration,
}

/// One `SELECT`. Values are bound, never part of the text.
#[must_use]
pub struct PgQuery<'a> {
    source: &'a ReadOnlyPostgres,
    sql: String,
    arguments: PgArguments,
    bound: Result<(), String>,
    time: Duration,
}

impl ReadOnlyPostgres {
    pub(super) async fn connect(
        url: &Secret,
        name: &'static str,
        limits: &Limits,
        gate: Gate,
        redactor: Redactor,
    ) -> Result<Self, SourceError> {
        // The error can quote the address.
        let options: PgConnectOptions =
            url.expose().parse().map_err(|_| SourceError::Unreachable {
                server: name.into(),
                detail: "the address is not valid".into(),
            })?;
        let options = options
            .application_name("migrate (read only)")
            // Works behind PgBouncer.
            .statement_cache_capacity(0)
            .disable_statement_logging();
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .acquire_timeout(Duration::from_secs(10))
            .connect_lazy_with(options);
        let inner = Inner {
            pool,
            name,
            gate,
            redactor,
            // A long statement stops vacuum from cleaning up on a live server.
            query_time: limits.query_time.min(Duration::from_secs(60)),
        };
        let mut source = Self {
            inner: Arc::new(inner),
            version: 0,
        };
        let sql = "SELECT current_setting('server_version_num')::int";
        source.version = source.query(sql).scalar().await?;
        Ok(source)
    }

    pub fn version(&self) -> i32 {
        self.version
    }

    pub fn name(&self) -> &'static str {
        self.inner.name
    }

    pub(super) fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// Only a statement that starts with `SELECT` or `WITH` is sent.
    pub fn query(&self, sql: impl Into<String>) -> PgQuery<'_> {
        PgQuery {
            source: self,
            sql: sql.into(),
            arguments: PgArguments::default(),
            bound: Ok(()),
            time: self.inner.query_time,
        }
    }

    fn error(&self, error: &sqlx::Error) -> SourceError {
        let server = self.inner.name.to_owned();
        match error {
            sqlx::Error::Database(database) => {
                let code = database.code().unwrap_or_default().into_owned();
                match code.as_str() {
                    // Waited longer than lock_timeout.
                    "55P03" => SourceError::Locked { server },
                    // Cancelled by statement_timeout.
                    "57014" => SourceError::TimedOut { server },
                    // Out of memory, disk full, too large.
                    "53200" | "53100" | "54000" | "53400" => SourceError::TooLarge { server },
                    _ => {
                        // Unknown table, column or missing right: names only.
                        let names = matches!(code.as_str(), "42P01" | "42703" | "42501");
                        let detail =
                            without_values(&self.inner.redactor, database.message(), names);
                        SourceError::Refused {
                            server,
                            code,
                            detail,
                        }
                    }
                }
            }
            sqlx::Error::ColumnDecode { index, .. } => SourceError::Answer {
                server,
                detail: format!("cannot read column {index}"),
            },
            sqlx::Error::Decode(_) | sqlx::Error::ColumnNotFound(_) | sqlx::Error::RowNotFound => {
                SourceError::Answer {
                    server,
                    detail: "cannot read the rows".into(),
                }
            }
            other => SourceError::Unreachable {
                server,
                detail: without_values(&self.inner.redactor, &other.to_string(), false),
            },
        }
    }

    /// Tells whether two connections lead to the same database, whatever its address is.
    pub(super) async fn identity(&self) -> Result<String, SourceError> {
        self.query(
            "SELECT concat_ws('/', extract(epoch FROM pg_postmaster_start_time())::text, \
             (SELECT oid::text FROM pg_database WHERE datname = current_database()), \
             pg_is_in_recovery()::text)",
        )
        .scalar()
        .await
    }

    /// Reads no more rows once they have `limit` bytes. Then the second value is true.
    async fn run(&self, query: PgQuery<'_>, limit: u64) -> Result<(Vec<PgRow>, bool), SourceError> {
        let inner = &self.inner;
        if !reads(&query.sql) {
            return Err(SourceError::NotARead);
        }
        query.bound.clone().map_err(|detail| SourceError::Answer {
            server: inner.name.into(),
            detail,
        })?;
        inner.gate.wait().await?;
        // Without `row_security` the server refuses to answer instead of leaving rows out.
        let mut settings = format!(
            "SET LOCAL statement_timeout = {}; SET LOCAL lock_timeout = 2000; \
             SET LOCAL row_security = off; \
             SET LOCAL idle_in_transaction_session_timeout = 60000; \
             SET LOCAL max_parallel_workers_per_gather = 0; SET LOCAL work_mem = '32MB';",
            query.time.as_millis()
        );
        if self.version >= 140_000 {
            // Ends the query soon after we are gone.
            settings.push_str(" SET LOCAL client_connection_check_interval = 5000;");
        }
        let request = async {
            let mut connection = inner.pool.acquire().await?;
            let mut transaction = connection
                .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
                .await?;
            sqlx::raw_sql(AssertSqlSafe(settings))
                .execute(&mut *transaction)
                .await?;
            let sql = AssertSqlSafe(query.sql);
            let (mut rows, mut total) = (Vec::new(), 0);
            let is_whole = {
                let query = sqlx::query_with::<Postgres, _>(sql, query.arguments);
                let mut stream = query.persistent(false).fetch(&mut *transaction);
                loop {
                    let Some(row) = stream.try_next().await? else {
                        break true;
                    };
                    total += size(&row);
                    rows.push(row);
                    if total >= limit {
                        break false;
                    }
                }
            };
            if is_whole {
                transaction.rollback().await?;
            } else {
                // The rest would still be sent to a connection that goes on.
                drop(transaction);
                connection.close_on_drop();
            }
            Ok((rows, !is_whole))
        };
        let request = async { request.await.map_err(|error| self.error(&error)) };
        let (rows, cut) = inner.gate.run(request).await?;
        inner.gate.pay(rows.iter().map(size).sum()).await?;
        Ok((rows, cut))
    }
}

/// Bytes of the values of a row.
fn size(row: &PgRow) -> u64 {
    let columns = (0..row.len()).filter_map(|n| row.try_get_raw(n).ok());
    let sizes = columns.map(|value| value.as_bytes().map_or(0, <[u8]>::len));
    sizes.sum::<usize>() as u64
}

impl<'a> PgQuery<'a> {
    pub fn bind<T>(mut self, value: T) -> Self
    where
        T: sqlx::Encode<'a, Postgres> + sqlx::Type<Postgres>,
    {
        if self.arguments.add(value).is_err() {
            self.bound = Err("cannot send a value".into());
        }
        self
    }

    /// A shorter limit than the default one.
    pub fn time(mut self, time: Duration) -> Self {
        self.time = time.min(self.time);
        self
    }

    pub async fn rows(self) -> Result<Vec<PgRow>, SourceError> {
        let source = self.source;
        match source.run(self, LARGEST_ANSWER).await? {
            (rows, false) => Ok(rows),
            _ => Err(SourceError::TooLarge {
                server: source.name().into(),
            }),
        }
    }

    /// The first rows, until they have so many `bytes`. Then the second value is true, and
    /// more rows can follow.
    pub async fn page(self, bytes: u64) -> Result<(Vec<PgRow>, bool), SourceError> {
        self.source.run(self, bytes).await
    }

    pub async fn all<T: for<'r> FromRow<'r, PgRow>>(self) -> Result<Vec<T>, SourceError> {
        let source = self.source;
        let rows = self.rows().await?;
        let rows = rows.iter().map(T::from_row).collect::<Result<_, _>>();
        rows.map_err(|error| source.error(&error))
    }

    pub async fn one<T: for<'r> FromRow<'r, PgRow>>(self) -> Result<T, SourceError> {
        let source = self.source;
        let mut rows = self.all().await?;
        rows.pop()
            .ok_or_else(|| source.error(&sqlx::Error::RowNotFound))
    }

    /// The first column of the only row.
    pub async fn scalar<T>(self) -> Result<T, SourceError>
    where
        (T,): for<'r> FromRow<'r, PgRow>,
    {
        Ok(self.one::<(T,)>().await?.0)
    }
}
