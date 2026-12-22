use std::str::FromStr as _;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_core::context::Context;
use app_core::jobs::{JobError, JobHandler, JobQueue as _, NewJob};
use async_trait::async_trait;
use serde_json::{Value, json};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgSslMode};
use sqlx::{AssertSqlSafe, PgPool};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};
use tokio_util::sync::CancellationToken;

use crate::store::{Backoff, Claim, JobState, Room};
use crate::{Metrics, PgQueue, Worker, WorkerConfig, store};

pub const LEASE: Duration = Duration::from_secs(60);
pub const BACKOFF: Backoff = Backoff {
    first: Duration::from_secs(10),
    max: Duration::from_secs(3600),
};

pub fn secs(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

pub fn millis(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

/// The jobs tables in a schema of their own. The schema has a function `now()`
/// that is found before the real one, so tests move the clock of the database
/// instead of waiting.
pub struct Db {
    pub pool: PgPool,
    pub schema: String,
    owned: bool,
}

pub fn options(schema: &str) -> PgConnectOptions {
    let url = std::env::var("DATABASE_URL").expect("DATABASE_URL is the lane's database");
    PgConnectOptions::from_str(&url)
        .unwrap()
        .ssl_mode(PgSslMode::Disable)
        .options([("search_path", format!("{schema},pg_catalog"))])
}

impl Db {
    pub async fn new() -> Self {
        let schema = format!("jobs_test_{}", uuid::Uuid::new_v4().simple());
        let db = Self::open(schema, true);
        let schema = &db.schema;
        let setup = format!(
            "CREATE SCHEMA {schema};
             CREATE TABLE {schema}.clock (moved interval NOT NULL, frozen timestamptz);
             INSERT INTO {schema}.clock VALUES ('0', NULL);
             CREATE FUNCTION {schema}.now() RETURNS timestamptz LANGUAGE sql STABLE AS
                 'SELECT coalesce(frozen, pg_catalog.now()) + moved FROM {schema}.clock';"
        );
        sqlx::raw_sql(AssertSqlSafe(setup))
            .execute(&db.pool)
            .await
            .unwrap();
        sqlx::raw_sql(include_str!(
            "../../../../migrations/postgres/0003_jobs.sql"
        ))
        .execute(&db.pool)
        .await
        .unwrap();
        db
    }

    /// A schema that another process made.
    pub fn existing(schema: String) -> Self {
        Self::open(schema, false)
    }

    fn open(schema: String, owned: bool) -> Self {
        let pool = PgPoolOptions::new()
            .max_connections(10)
            .connect_lazy_with(options(&schema));
        Self {
            pool,
            schema,
            owned,
        }
    }

    pub async fn sql(&self, sql: &'static str) {
        sqlx::raw_sql(sql).execute(&self.pool).await.unwrap();
    }

    pub async fn advance(&self, time: Duration) {
        sqlx::query("UPDATE clock SET moved = moved + $1")
            .bind(store::interval(time))
            .execute(&self.pool)
            .await
            .unwrap();
    }

    /// Stops the clock, for exact comparisons.
    pub async fn freeze(&self) {
        self.sql("UPDATE clock SET frozen = pg_catalog.now()").await;
    }

    pub async fn enqueue(&self, job: NewJob) {
        PgQueue(self.pool.clone()).enqueue(job).await.unwrap();
    }

    pub async fn claim(&self, kind: &'static str, limit: usize) -> Vec<Claim> {
        let room = Room {
            kind,
            free: limit,
            running: 0,
        };
        store::claim(&self.pool, &[room], limit, LEASE)
            .await
            .unwrap()
    }

    pub async fn rows(&self) -> Vec<Row> {
        sqlx::query_as(
            "SELECT id, kind, state, attempt, max_attempts, last_error,
                 extract(epoch FROM run_at - now())::float8 AS due_in,
                 extract(epoch FROM locked_until - now())::float8 AS lease
             FROM jobs ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    /// The only job of this kind.
    pub async fn row(&self, kind: &str) -> Row {
        let mut rows = self.rows().await;
        rows.retain(|row| row.kind == kind);
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows.remove(0)
    }

    pub async fn wait_for(&self, kind: &str, state: JobState) -> Row {
        let end = Instant::now() + secs(20);
        loop {
            let rows = self.rows().await;
            if let Some(row) = rows
                .iter()
                .find(|row| row.kind == kind && row.state == state)
            {
                return row.clone();
            }
            assert!(Instant::now() < end, "{kind} is not {state:?}: {rows:?}");
            sleep(millis(10)).await;
        }
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        if !self.owned {
            return;
        }
        let (options, schema) = (options(&self.schema), self.schema.clone());
        // A test that panics can still have a transaction open. Its schema then stays
        // until the next `dev lane-db reset`, but the test must not hang.
        let drop_schema = async move {
            use sqlx::ConnectOptions as _;
            let mut connection = options.connect().await?;
            let sql = format!(
                "SET client_min_messages = warning; SET lock_timeout = '2s'; DROP SCHEMA {schema} CASCADE"
            );
            sqlx::raw_sql(AssertSqlSafe(sql))
                .execute(&mut connection)
                .await
        };
        let run = move || {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let _ = runtime.block_on(drop_schema);
        };
        let _ = std::thread::spawn(run).join();
    }
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Row {
    pub id: i64,
    pub kind: String,
    pub state: JobState,
    pub attempt: i32,
    pub max_attempts: i32,
    pub last_error: Option<String>,
    pub due_in: f64,
    pub lease: Option<f64>,
}

pub async fn wait_until(what: &str, mut condition: impl AsyncFnMut() -> bool) {
    let end = Instant::now() + secs(20);
    while !condition().await {
        assert!(Instant::now() < end, "waited too long: {what}");
        sleep(millis(10)).await;
    }
}

pub fn job(kind: &'static str) -> NewJob {
    NewJob::new(kind, json!({}))
}

pub fn handler<F>(
    kind: &'static str,
    run: impl Fn(Value, CancellationToken) -> F + Send + Sync + 'static,
) -> Arc<dyn JobHandler>
where
    F: Future<Output = Result<(), JobError>> + Send + 'static,
{
    scheduled(kind, None, run)
}

pub fn scheduled<F>(
    kind: &'static str,
    every: Option<Duration>,
    run: impl Fn(Value, CancellationToken) -> F + Send + Sync + 'static,
) -> Arc<dyn JobHandler>
where
    F: Future<Output = Result<(), JobError>> + Send + 'static,
{
    Arc::new(TestHandler(kind, every, 4, run))
}

pub fn limited<F>(
    kind: &'static str,
    max_parallel: usize,
    run: impl Fn(Value, CancellationToken) -> F + Send + Sync + 'static,
) -> Arc<dyn JobHandler>
where
    F: Future<Output = Result<(), JobError>> + Send + 'static,
{
    Arc::new(TestHandler(kind, None, max_parallel, run))
}

struct TestHandler<R>(&'static str, Option<Duration>, usize, R);

#[async_trait]
impl<R, F> JobHandler for TestHandler<R>
where
    R: Fn(Value, CancellationToken) -> F + Send + Sync,
    F: Future<Output = Result<(), JobError>> + Send + 'static,
{
    fn kind(&self) -> &'static str {
        self.0
    }

    fn every(&self) -> Option<Duration> {
        self.1
    }

    fn max_parallel(&self) -> usize {
        self.2
    }

    async fn run(
        &self,
        _context: &Context,
        payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        (self.3)(payload, stop).await
    }
}

pub fn context(pool: PgPool) -> Context {
    Context {
        postgres: pool,
        ..app_core::testing::context()
    }
}

pub struct Running {
    pub metrics: Arc<Metrics>,
    pub stop: CancellationToken,
    pub task: JoinHandle<()>,
}

impl Running {
    /// Returns how long it took.
    pub async fn stop(self) -> Duration {
        let start = Instant::now();
        self.stop.cancel();
        self.task.await.unwrap();
        start.elapsed()
    }
}

pub fn start(pool: &PgPool, handlers: Vec<Arc<dyn JobHandler>>, config: WorkerConfig) -> Running {
    let (metrics, stop) = (Arc::new(Metrics::default()), CancellationToken::new());
    let handlers = handlers.into_iter().chain(crate::jobs()).collect();
    let worker = Worker::new(context(pool.clone()), handlers, config, metrics.clone()).unwrap();
    let task = tokio::spawn(worker.run(stop.clone()));
    Running {
        metrics,
        stop,
        task,
    }
}

/// Between the worker and Postgres: loses the connection on demand, or keeps back
/// the answers, and counts the statements that pass.
pub struct Proxy {
    pub port: u16,
    pub statements: Arc<AtomicU64>,
    up: watch::Sender<bool>,
    stall: Arc<Stall>,
}

/// Connections with a lower number get no answers. Unless `swallow` is set, Postgres
/// still does what they ask.
#[derive(Default)]
struct Stall {
    below: watch::Sender<u64>,
    /// Postgres hears nothing more either, not even that the client has gone.
    swallow: AtomicBool,
    connections: AtomicU64,
    /// Stall when a message contains these bytes.
    at: Mutex<Option<&'static [u8]>>,
}

impl Stall {
    fn stall(&self) {
        self.below
            .send_replace(self.connections.load(Ordering::SeqCst));
    }

    fn swallows(&self, number: u64) -> bool {
        self.swallow.load(Ordering::SeqCst) && number < *self.below.borrow()
    }

    async fn answers(
        &self,
        number: u64,
        from: &mut (impl AsyncReadExt + Unpin),
        to: &mut (impl AsyncWriteExt + Unpin),
    ) -> std::io::Result<()> {
        let mut below = self.below.subscribe();
        let mut buffer = vec![0; 16384];
        loop {
            let length = from.read(&mut buffer).await?;
            if length == 0 {
                return Ok(());
            }
            let _ = below.wait_for(|below| number >= *below).await;
            to.write_all(&buffer[..length]).await?;
        }
    }
}

impl Proxy {
    pub async fn new() -> Self {
        let target = options("public");
        let target = (target.get_host().to_owned(), target.get_port());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let statements = Arc::new(AtomicU64::new(0));
        let up = watch::Sender::new(true);
        let stall = Arc::new(Stall::default());
        let (count, state, stalls) = (statements.clone(), up.subscribe(), stall.clone());
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let (target, count, mut state) = (target.clone(), count.clone(), state.clone());
                let stall = stalls.clone();
                let number = stall.connections.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    if !*state.borrow_and_update() {
                        return;
                    }
                    let server = TcpStream::connect(target).await.unwrap();
                    client.set_nodelay(true).unwrap();
                    server.set_nodelay(true).unwrap();
                    let (mut from_client, mut to_client) = client.into_split();
                    let (mut from_server, mut to_server) = server.into_split();
                    let requests = async {
                        let copy =
                            copy_counting(&mut from_client, &mut to_server, &count, &stall, number);
                        let _ = copy.await;
                        if stall.swallows(number) {
                            std::future::pending::<()>().await;
                        }
                    };
                    tokio::select! {
                        () = requests => {}
                        _ = stall.answers(number, &mut from_server, &mut to_client) => {}
                        _ = state.changed() => {}
                    }
                });
            }
        });
        Self {
            port,
            statements,
            up,
            stall,
        }
    }

    pub fn pool(&self, db: &Db) -> PgPool {
        let options = options(&db.schema).port(self.port);
        PgPoolOptions::new()
            .acquire_timeout(secs(1))
            .connect_lazy_with(options)
    }

    /// Ends all connections and refuses new ones.
    pub fn cut(&self) {
        self.up.send_replace(false);
    }

    pub fn restore(&self) {
        self.up.send_replace(true);
    }

    /// All connections of now get no more answers. New ones work.
    pub fn stall(&self) {
        self.stall.stall();
    }

    /// The same as soon as a message to Postgres contains the bytes.
    pub fn stall_at(&self, text: &'static [u8]) {
        *self.stall.at.lock().unwrap() = Some(text);
    }

    /// As `stall_at`, but what the connections send from that message on does not
    /// arrive either.
    pub fn swallow_at(&self, text: &'static [u8]) {
        self.stall.swallow.store(true, Ordering::SeqCst);
        self.stall_at(text);
    }

    pub fn stalled(&self) -> bool {
        *self.stall.below.borrow() > 0
    }

    pub fn resume(&self) {
        self.stall.below.send_replace(0);
    }

    pub fn count(&self) -> u64 {
        self.statements.load(Ordering::SeqCst)
    }
}

/// Every message has a type and a length, except the first, which has no type.
async fn copy_counting(
    from: &mut (impl AsyncReadExt + Unpin),
    to: &mut (impl AsyncWriteExt + Unpin),
    count: &AtomicU64,
    stall: &Stall,
    number: u64,
) -> std::io::Result<()> {
    let mut first = true;
    loop {
        let mut kind = None;
        if !std::mem::take(&mut first) {
            kind = Some(from.read_u8().await?);
            // Execute, and Query for statements without parameters.
            if matches!(kind, Some(b'E' | b'Q')) {
                count.fetch_add(1, Ordering::SeqCst);
            }
        }
        let length = from.read_u32().await?;
        let mut body = vec![0; length as usize - 4];
        from.read_exact(&mut body).await?;
        {
            let mut at = stall.at.lock().unwrap();
            if at.is_some_and(|text| body.windows(text.len()).any(|part| part == text)) {
                *at = None;
                stall.stall();
            }
        }
        if stall.swallows(number) {
            continue;
        }
        if let Some(kind) = kind {
            to.write_u8(kind).await?;
        }
        to.write_u32(length).await?;
        to.write_all(&body).await?;
    }
}
