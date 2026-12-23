//! Claims jobs and runs them.
//!
//! One loop does all bookkeeping; each job has a task that supervises its
//! handler. The rule behind the timing: a handler has ended, as far as it can be
//! stopped from outside, before the database lets another worker have the job.
//! The end of a lease is therefore counted from before the query was sent.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use app_core::context::Context;
use app_core::jobs::{JobError, JobHandler};
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgListener, PgPoolOptions};
use tokio::sync::{Notify, watch};
use tokio::task::{JoinError, JoinSet};
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;

use crate::metrics::Metrics;
use crate::store::{self, Backoff, Claim, JobState, Outcome, Room};

#[derive(Debug, Clone)]
pub struct WorkerConfig {
    /// Jobs this process runs at the same time. Kinds have their own limit,
    /// [`JobHandler::max_parallel`]; a kind with as many as this can take every place.
    pub max_parallel: usize,
    /// How long a job stays with a dead worker. Extended every third of it.
    pub lease: Duration,
    /// Longest time between two looks at the table, in case a notification is
    /// lost.
    pub poll: Duration,
    /// Delay after the first failed attempt; doubles each time. The real delay
    /// is 50 to 100 % of it.
    pub retry_first: Duration,
    pub retry_max: Duration,
    /// Time for running jobs to stop at shutdown. [`Worker::run`] returns at most
    /// 1.5 seconds later.
    pub drain: Duration,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            max_parallel: 8,
            lease: Duration::from_secs(60),
            poll: Duration::from_secs(60),
            retry_first: Duration::from_secs(10),
            retry_max: Duration::from_hours(1),
            drain: Duration::from_secs(3),
        }
    }
}

impl WorkerConfig {
    fn backoff(&self) -> Backoff {
        Backoff {
            first: self.retry_first,
            max: self.retry_max,
        }
    }

    /// Time to stop by itself for a handler whose lease is about to end.
    fn grace(&self) -> Duration {
        self.lease / 6
    }

    fn query_timeout(&self) -> Duration {
        (self.lease / 4).min(Duration::from_secs(5))
    }
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum SetupError {
    #[error("two handlers for jobs of kind `{0}`")]
    DuplicateKind(&'static str),
    #[error("jobs of kind `{0}` have an interval below one second")]
    Interval(&'static str),
    #[error("jobs of kind `{0}` may never run: their limit is 0")]
    MaxParallel(&'static str),
}

pub struct Worker {
    context: Context,
    config: WorkerConfig,
    handlers: HashMap<&'static str, Arc<dyn JobHandler>>,
    /// Kinds with a schedule.
    scheduled: Vec<&'static str>,
    /// Own connections: jobs that use up the shared ones must not cost us the
    /// leases.
    connections: Arc<Connections>,
    metrics: Arc<Metrics>,
}

/// A pool that can be replaced. sqlx checks a connection that comes back without a
/// time limit, so one that went silent keeps its place in the pool, until there is none
/// left.
struct Connections {
    options: PgConnectOptions,
    timeout: Duration,
    pool: Mutex<PgPool>,
}

impl Connections {
    fn new(options: PgConnectOptions, timeout: Duration) -> Self {
        let pool = Mutex::new(Self::open(&options, timeout));
        Self {
            options,
            timeout,
            pool,
        }
    }

    fn open(options: &PgConnectOptions, timeout: Duration) -> PgPool {
        PgPoolOptions::new()
            .max_connections(2)
            .acquire_timeout(timeout)
            .connect_lazy_with(options.clone())
    }

    fn pool(&self) -> PgPool {
        let pool = self.pool.lock().unwrap_or_else(PoisonError::into_inner);
        pool.clone()
    }

    fn replace(&self) {
        let new = Self::open(&self.options, self.timeout);
        *self.pool.lock().unwrap_or_else(PoisonError::into_inner) = new;
    }
}

impl Worker {
    pub fn new(
        context: Context,
        handlers: Vec<Arc<dyn JobHandler>>,
        config: WorkerConfig,
        metrics: Arc<Metrics>,
    ) -> Result<Self, SetupError> {
        let mut by_kind = HashMap::new();
        let mut scheduled = vec![];
        for handler in handlers {
            let kind = handler.kind();
            if handler.max_parallel() == 0 {
                return Err(SetupError::MaxParallel(kind));
            }
            if let Some(every) = handler.every() {
                if every < Duration::from_secs(1) {
                    return Err(SetupError::Interval(kind));
                }
                scheduled.push(kind);
            }
            if by_kind.insert(kind, handler).is_some() {
                return Err(SetupError::DuplicateKind(kind));
            }
        }
        let options = context.postgres.connect_options();
        // The server gives up before we do, and lets go of the locks. Compiling
        // short queries like ours can only cost time.
        let limit = config.query_timeout().as_millis();
        let options = (*options).clone().application_name("jobs").options([
            ("lock_timeout", (limit / 5).to_string()),
            ("statement_timeout", (limit * 4 / 5).to_string()),
            // Or a claim whose connection goes silent before the commit keeps its
            // jobs locked until TCP gives up, which can take hours.
            ("idle_in_transaction_session_timeout", limit.to_string()),
            ("jit", "off".to_owned()),
        ]);
        let connections = Arc::new(Connections::new(options, config.query_timeout()));
        Ok(Self {
            context,
            config,
            handlers: by_kind,
            scheduled,
            connections,
            metrics,
        })
    }

    /// Runs jobs until `stop`. Works through any loss of the database.
    ///
    /// Then takes no more jobs, tells the running ones to stop, and ends those
    /// that have not after `drain`. Their jobs are free for other workers at once.
    pub async fn run(self, stop: CancellationToken) {
        let signals = Arc::new(Signals::default());
        let _listener = AbortOnDropHandle::new(tokio::spawn(listen(
            self.connections.options.clone(),
            signals.clone(),
            self.config.query_timeout(),
            self.config.poll,
        )));
        let now = Instant::now();
        let mut state = Loop {
            worker: &self,
            stop: &stop,
            running: HashMap::new(),
            tasks: JoinSet::new(),
            registered: false,
            misses: 0,
            down: false,
            renew_at: now,
        };
        let mut look_at = now;
        loop {
            // Leases come before a look, since that can take several queries.
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                () = signals.renew.notified() => state.renew_at = Instant::now(),
                Some(ended) = state.tasks.join_next() => {
                    state.ended(ended);
                    look_at = Instant::now();
                }
                () = sleep_until(state.renew_at), if !state.running.is_empty() => {
                    let _ = state.renew().await;
                }
                () = sleep_until(look_at) => look_at = Instant::now() + state.look().await,
                () = signals.wake.notified() => {
                    // Without room it can wait until a job ends.
                    if state.running.len() < self.config.max_parallel {
                        look_at = Instant::now();
                    }
                }
            }
        }
        state.drain().await;
    }
}

/// What a supervisor needs to know about its job's lease.
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// When to ask the handler to stop.
    stop_at: Instant,
    /// When to end it.
    kill_at: Instant,
}

struct Slot {
    kind: &'static str,
    limits: watch::Sender<Limits>,
}

type Key = (i64, i32);

struct Loop<'a> {
    worker: &'a Worker,
    stop: &'a CancellationToken,
    running: HashMap<Key, Slot>,
    tasks: JoinSet<Key>,
    registered: bool,
    /// Looks in a row that found due jobs but got none.
    misses: u32,
    /// The last query failed; logged once per outage.
    down: bool,
    renew_at: Instant,
}

impl Loop<'_> {
    /// Limits the time of a query, so that a dead connection or a shutdown does
    /// not hold up the loop.
    async fn query<T>(&mut self, query: impl Future<Output = sqlx::Result<T>>) -> Option<T> {
        if self.stop.is_cancelled() {
            return None;
        }
        let result = tokio::select! {
            result = timeout(self.worker.config.query_timeout(), query) => result,
            // If a claim is given up during its commit, its jobs are only free again
            // after their lease. So let it finish.
            () = async {
                self.stop.cancelled().await;
                sleep(Duration::from_millis(500)).await;
            } => return None,
        };
        let error = match result {
            Ok(Ok(value)) => {
                if std::mem::take(&mut self.down) {
                    tracing::info!("jobs: the database is back");
                }
                return Some(value);
            }
            Ok(Err(sqlx::Error::PoolTimedOut)) | Err(_) => {
                self.worker.connections.replace();
                "no connection or answer in time".to_owned()
            }
            Ok(Err(error)) => error.to_string(),
        };
        if !std::mem::replace(&mut self.down, true) {
            tracing::error!(error, "jobs: cannot use the database, trying again");
        }
        None
    }

    fn lease_from(&self, sent: Instant) -> Limits {
        let config = &self.worker.config;
        Limits {
            stop_at: sent + config.lease - config.grace(),
            kill_at: sent + config.lease,
        }
    }

    /// Returns whether it worked.
    async fn renew(&mut self) -> bool {
        let worker = self.worker;
        let lease = worker.config.lease;
        let claims: Vec<_> = self.running.keys().copied().collect();
        let pool = worker.connections.pool();
        let sent = Instant::now();
        let Some(valid) = self.query(store::renew(&pool, &claims, lease)).await else {
            self.renew_at = Instant::now() + lease / 12;
            return false;
        };
        self.renew_at = sent + lease / 3;
        let limits = self.lease_from(sent);
        for (key, slot) in &self.running {
            if valid.contains(key) {
                slot.limits.send_replace(limits);
            } else {
                // Cancelled. Or it has just ended, and then this does nothing.
                slot.limits.send_modify(|old| {
                    let now = Instant::now();
                    old.stop_at = old.stop_at.min(now);
                    old.kill_at = old.kill_at.min(now + worker.config.grace());
                });
            }
        }
        true
    }

    /// Does all that is due, and returns the time to the next look.
    async fn look(&mut self) -> Duration {
        match self.do_due().await {
            Some(wait) => wait,
            None => self
                .worker
                .config
                .poll
                .min(Duration::from_secs(rand::random_range(2..=5))),
        }
    }

    async fn do_due(&mut self) -> Option<Duration> {
        let worker = self.worker;
        let (pool, config) = (&worker.connections.pool(), &worker.config);
        if !self.registered {
            let schedules: Vec<_> = worker
                .handlers
                .iter()
                .filter_map(|(kind, handler)| Some((*kind, handler.every()?)))
                .collect();
            self.query(store::register(pool, &schedules)).await?;
            self.registered = true;
        }
        let rooms = self.rooms();
        let kinds: Vec<_> = rooms.iter().map(|room| room.kind).collect();
        let next = store::next(pool, &kinds, &worker.scheduled, config.lease);
        let next = self.query(next).await?;
        let due = |seconds: Option<f64>| seconds.is_some_and(|seconds| seconds <= 0.0);
        // Part of the time a query has, so that a held key does not end it half way.
        let time = config.query_timeout() / 3;
        let mut again = false;
        // Our own first: if the clock jumped forward, they only look expired. After a
        // failure here the rest goes on, or one bad row could stop all jobs.
        if due(next.expired) && (self.running.is_empty() || self.renew().await) {
            let freed = store::recover(pool, config.backoff(), config.lease, time);
            let freed = self.query(freed).await.unwrap_or(0);
            if freed > 0 {
                tracing::warn!(jobs = freed, "jobs: took over jobs of a lost worker");
                again = true;
            }
        }
        if due(next.schedule) {
            let added = store::trigger(pool, &worker.scheduled, time);
            again |= self.query(added).await.unwrap_or(0) > 0;
        }
        if again || due(next.ready) {
            again |= self.claim(&rooms).await? > 0;
        }
        if again {
            self.misses = 0;
            return Some(Duration::ZERO);
        }
        let waits = [next.ready, next.schedule, next.expired];
        let wait = waits.into_iter().flatten().fold(f64::INFINITY, f64::min);
        if wait <= 0.0 {
            // What is due but was not taken is locked. By another worker, for a
            // moment, or by a transaction that adds it again; that one notifies us.
            self.misses += 1;
            return Some(Duration::from_millis(25 << self.misses.min(6)));
        }
        self.misses = 0;
        let wait = Duration::try_from_secs_f64(wait).unwrap_or(config.poll);
        Some(wait.min(config.poll))
    }

    /// The kinds this worker can take more of.
    fn rooms(&self) -> Vec<Room> {
        let config = &self.worker.config;
        let left = config.max_parallel.saturating_sub(self.running.len());
        let rooms = self.worker.handlers.iter().map(|(&kind, handler)| {
            let running = self
                .running
                .values()
                .filter(|slot| slot.kind == kind)
                .count();
            Room {
                kind,
                free: handler.max_parallel().saturating_sub(running).min(left),
                running,
            }
        });
        rooms.filter(|room| room.free > 0).collect()
    }

    async fn claim(&mut self, rooms: &[Room]) -> Option<usize> {
        let worker = self.worker;
        let config = &worker.config;
        let left = config.max_parallel.saturating_sub(self.running.len());
        if rooms.is_empty() || left == 0 {
            return Some(0);
        }
        let sent = Instant::now();
        let pool = worker.connections.pool();
        let claims = store::claim(&pool, rooms, left, config.lease);
        let claims = self.query(claims).await?;
        let count = claims.len();
        if self.running.is_empty() {
            self.renew_at = sent + config.lease / 3;
        }
        for claim in claims {
            let Some((&kind, handler)) = worker.handlers.get_key_value(claim.kind.as_str()) else {
                continue;
            };
            let key = (claim.id, claim.attempt);
            let (limits, receiver) = watch::channel(self.lease_from(sent));
            self.running.insert(key, Slot { kind, limits });
            worker.metrics.update(kind, |metrics| metrics.started += 1);
            self.tasks.spawn(supervise(
                Supervisor {
                    connections: worker.connections.clone(),
                    context: worker.context.clone(),
                    metrics: worker.metrics.clone(),
                    backoff: config.backoff(),
                    query_timeout: config.query_timeout(),
                    lease: config.lease,
                },
                handler.clone(),
                kind,
                claim,
                receiver,
            ));
        }
        Some(count)
    }

    fn ended(&mut self, ended: Result<Key, JoinError>) {
        match ended {
            Ok(key) => {
                self.running.remove(&key);
            }
            // Handlers run in a task of their own, so this is a bug in this file.
            Err(error) => tracing::error!(%error, "jobs: a supervisor ended"),
        }
    }

    async fn drain(mut self) {
        let config = &self.worker.config;
        let now = Instant::now();
        let end = now + config.drain;
        for slot in self.running.values() {
            slot.limits.send_modify(|limits| {
                limits.stop_at = now;
                limits.kill_at = limits.kill_at.min(end);
            });
        }
        // The rest is time to record the results.
        let result = tokio::time::timeout_at(end + Duration::from_millis(900), async {
            while let Some(ended) = self.tasks.join_next().await {
                self.ended(ended);
            }
        });
        if result.await.is_err() {
            let jobs = self.running.len();
            tracing::warn!(
                jobs,
                "jobs: some did not stop; they run again after their lease"
            );
        }
    }
}

struct Supervisor {
    connections: Arc<Connections>,
    context: Context,
    metrics: Arc<Metrics>,
    backoff: Backoff,
    query_timeout: Duration,
    lease: Duration,
}

/// Runs one job within its limits, and records the result.
async fn supervise(
    supervisor: Supervisor,
    handler: Arc<dyn JobHandler>,
    kind: &'static str,
    claim: Claim,
    mut limits: watch::Receiver<Limits>,
) -> Key {
    let Supervisor {
        context, metrics, ..
    } = supervisor;
    let key = (claim.id, claim.attempt);
    let stop = CancellationToken::new();
    let stopped = stop.clone();
    let started = Instant::now();
    // A task of its own contains a panic. Dropping the handle ends the task.
    let mut task = AbortOnDropHandle::new(tokio::spawn(async move {
        handler.run(&context, claim.payload, stopped).await
    }));
    let mut killed = false;
    let result = loop {
        let Limits { stop_at, kill_at } = *limits.borrow_and_update();
        tokio::select! {
            result = &mut task => break result,
            Ok(()) = limits.changed() => {}
            () = sleep_until(kill_at), if !killed => {
                // The loop then waits until the handler is really gone, which
                // takes until its next `await`.
                task.abort();
                killed = true;
            }
            () = sleep_until(stop_at), if !stop.is_cancelled() => stop.cancel(),
        }
    };
    let asked_to_stop = stop.is_cancelled();
    let mut panicked = false;
    let outcome = match result {
        Ok(Ok(())) => Outcome::Done,
        Ok(Err(JobError::Retry(_))) if asked_to_stop => Outcome::Release,
        Ok(Err(JobError::Retry(error))) => Outcome::Retry(error),
        Ok(Err(JobError::Fatal(error))) => Outcome::Fatal(error),
        Err(error) => match error.try_into_panic() {
            Ok(panic) => {
                panicked = true;
                let text = panic.downcast_ref::<&str>().map(|text| (*text).to_owned());
                let text = text.or_else(|| panic.downcast_ref::<String>().cloned());
                Outcome::Retry(format!("Panic: {}", text.unwrap_or_default()))
            }
            Err(_) => Outcome::Release,
        },
    };
    let ended = Instant::now();
    let busy = ended - started;
    let state = loop {
        let pool = supervisor.connections.pool();
        let settle = store::settle(&pool, key, &outcome, supervisor.backoff);
        if let Ok(Ok(state)) = timeout(supervisor.query_timeout, settle).await {
            break state;
        }
        // Given up, the job runs again when its lease has ended. Not later than one
        // lease, or an open transaction could keep the place of this job in the worker
        // for as long as it likes.
        let give_up_at = limits.borrow().kill_at.min(ended + supervisor.lease);
        if Instant::now() >= give_up_at {
            break None;
        }
        sleep(supervisor.query_timeout / 10).await;
    };
    let (id, attempt) = key;
    metrics.update(kind, |metrics| {
        metrics.busy += busy;
        metrics.panicked += u64::from(panicked);
        *match (state, &outcome) {
            (None, _) => &mut metrics.lost,
            (Some(JobState::Failed), _) => &mut metrics.failed,
            (_, Outcome::Done) => &mut metrics.done,
            (_, Outcome::Release) => &mut metrics.released,
            _ => &mut metrics.retried,
        } += 1;
    });
    // The text of an error or a panic is only in the table: authors must not put
    // customer data in it, but a panic of a library can contain some.
    match (state, &outcome) {
        (None, _) => tracing::warn!(kind, id, attempt, "lost a job, its result is not recorded"),
        (Some(JobState::Failed), Outcome::Release) => {
            tracing::info!(kind, id, attempt, "job cancelled, or left to a newer one")
        }
        (Some(JobState::Failed), _) => tracing::error!(kind, id, attempt, "job failed"),
        (Some(_), Outcome::Retry(_)) => tracing::warn!(kind, id, attempt, "job will be retried"),
        _ => tracing::debug!(kind, id, attempt, ?busy, "job ended"),
    }
    key
}

#[derive(Default)]
struct Signals {
    /// There may be a job.
    wake: Notify,
    /// A job was cancelled; the renewal finds out whether it is one of ours.
    renew: Notify,
}

/// Passes on the notifications of the database, and connects again if needed. An idle
/// connection is checked once per `poll`, since a silent one looks the same.
async fn listen(
    options: PgConnectOptions,
    signals: Arc<Signals>,
    query_timeout: Duration,
    poll: Duration,
) {
    let connect = async || -> sqlx::Result<PgListener> {
        // A pool for each connection: a listener that is dropped keeps its place until
        // the server answers, so a silent one would use up the places of the others.
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .connect_lazy_with(options.clone());
        let mut listener = PgListener::connect_with(&pool).await?;
        listener.eager_reconnect(false);
        let channel: String = sqlx::query_scalar("SELECT 'jobs.' || current_schema()")
            .fetch_one(&mut listener)
            .await?;
        listener.listen(&channel).await?;
        Ok(listener)
    };
    loop {
        if let Ok(Ok(mut listener)) = timeout(query_timeout, connect()).await {
            // Whatever was sent before we listened is lost.
            signals.wake.notify_one();
            signals.renew.notify_one();
            loop {
                match timeout(poll, listener.try_recv()).await {
                    Ok(Ok(Some(message))) if message.payload() == "cancel" => {
                        signals.renew.notify_one();
                    }
                    Ok(Ok(Some(_))) => signals.wake.notify_one(),
                    Ok(_) => break,
                    Err(_) => {
                        let check = sqlx::query("SELECT 1").execute(&mut listener);
                        if !matches!(timeout(query_timeout, check).await, Ok(Ok(_))) {
                            break;
                        }
                    }
                }
            }
        }
        sleep(Duration::from_millis(rand::random_range(1000..3000))).await;
    }
}
