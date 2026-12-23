//! Parts that can crash and fail, for the tests of the whole pipeline.
#![allow(dead_code, clippy::unwrap_used)]

pub mod disk;
pub mod faults;
pub mod persons;
pub mod server;

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll};
use std::time::Duration;

use app_core::clickhouse::ClickHouse;
use app_core::context::Context;
use app_core::event::{CapturedEvent, LogRecord};
use app_core::log::{Consumer as Name, DurableLog, Stream};
use app_core::teams::Team;
use app_core::testing::{context_with, new_team, seed};
use app_ingest::{Consumer, Options};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;
use uuid::Uuid;

/// Without pauses, for tests.
pub fn fast() -> Options {
    Options {
        interval: Duration::ZERO,
        gather: Duration::ZERO,
        retry: Duration::from_millis(200),
        insert_timeout: Duration::from_secs(5),
        ..Options::default()
    }
}

pub struct World {
    pub context: Context,
    pub team: Team,
    pub other: Team,
    pub directory: Arc<tempfile::TempDir>,
}

/// A context with two teams of its own and a directory of its own. `change` sets
/// the first team up.
pub async fn world(change: impl FnOnce(&mut Team)) -> World {
    static SEEDED: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
    let base = context_with(vec![]);
    SEEDED.get_or_init(|| seed(&base)).await;
    let (mut team, other) = (new_team(&base).await, new_team(&base).await);
    change(&mut team);
    let directory = Arc::new(tempfile::tempdir().unwrap());
    let mut context = context_with(vec![team.clone(), other.clone()]);
    let mut config = (*context.config).clone();
    config.data_dir = directory.path().to_owned();
    // The window must reach back to the events of this test past those that all other
    // tests, also earlier runs, stored in the same database.
    config.cache_bytes = 1 << 30;
    context.config = Arc::new(config);
    context.log = Arc::new(disk::NamedLog::default());
    // Each test process opens many contexts.
    context.postgres = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_lazy(&context.config.database_url.0)
        .unwrap();
    // Connected now, because a login waits 819 times while it hashes the password.
    // Nearly all of the points at which a test can crash the pipeline would be there.
    let first = context.postgres.acquire().await.unwrap();
    let second = context.postgres.acquire().await.unwrap();
    drop((first, second));
    World {
        context,
        team,
        other,
        directory,
    }
}

/// More projects.
pub async fn add_teams(world: &mut World, count: usize) -> Vec<Team> {
    let mut teams = vec![];
    for _ in 0..count {
        teams.push(new_team(&world.context).await);
    }
    let all = [&teams[..], &[world.team.clone(), world.other.clone()]].concat();
    world.context.teams = context_with(all).teams;
    teams
}

pub fn with_clickhouse(context: &Context, url: &str) -> Context {
    let mut config = context.config.clickhouse.clone();
    config.url = url.into();
    let mut context = context.clone();
    context.clickhouse = ClickHouse::new(config).unwrap();
    context
}

pub fn at(second: i64) -> DateTime<Utc> {
    // Recent, because the window looks only a few days back.
    let today = Utc::now().date_naive().and_hms_opt(0, 0, 0).unwrap();
    today.and_utc() - chrono::Duration::days(1) + chrono::Duration::seconds(second)
}

pub fn event(
    team: &Team,
    name: &str,
    distinct_id: &str,
    n: u32,
    properties: &Value,
) -> CapturedEvent {
    let time = at(3600 + i64::from(n));
    CapturedEvent {
        token: team.api_token.clone(),
        uuid: Uuid::from_u128((team.id.0 as u128) << 64 | u128::from(n)),
        event: name.into(),
        distinct_id: distinct_id.into(),
        timestamp: time,
        // Different for each, as from a real clock.
        received_at: time + chrono::Duration::microseconds(500_000 + i64::from(n)),
        sent_at: None,
        ip: Some([203, 0, 113, 7].into()),
        historical_migration: false,
        skip_person_processing: false,
        properties: RawValue::from_string(properties.to_string()).unwrap(),
    }
}

pub async fn append(log: &dyn DurableLog, events: &[CapturedEvent]) {
    let records = events.iter().map(|event| event.encode().unwrap()).collect();
    log.append(Stream::Events, records).await.unwrap();
}

pub async fn is_drained(log: &dyn DurableLog) -> bool {
    let end = log.bounds(Stream::Events).await.unwrap().end;
    let position = log.position(Stream::Events, Name::Ingest).await;
    position.is_ok_and(|p| p.committed == end && p.prepared.is_none())
}

/// Runs a new consumer until the log is empty.
pub async fn drain(context: &Context, options: Options) {
    drain_within(Duration::from_secs(60), context, options).await;
}

pub async fn drain_within(limit: Duration, context: &Context, options: Options) {
    let work = async {
        let mut consumer = Consumer::open(context.clone(), options).await;
        while !is_drained(&*context.log).await {
            consumer.step().await;
        }
    };
    tokio::time::timeout(limit, work)
        .await
        .expect("the log is not drained");
}

/// Until this part says that it does not go on, and then a little longer. Returns the
/// reason.
pub async fn stopped(log: &dyn DurableLog, part: &str) -> String {
    let wait = async {
        loop {
            if let Some(reason) = app_ingest::metrics(log).await.stopped.get(part) {
                return reason.clone();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let reason = tokio::time::timeout(Duration::from_secs(30), wait).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    reason.expect("it goes on")
}

/// Stops a future for good when it has to wait for the `left`th time, which is where
/// a process can die.
pub struct CrashAt<F> {
    pub future: Pin<Box<F>>,
    pub left: usize,
}

impl<F: Future> Future for CrashAt<F> {
    /// `None` is a crash.
    type Output = Option<F::Output>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        if let Poll::Ready(value) = self.future.as_mut().poll(cx) {
            return Poll::Ready(Some(value));
        }
        self.left -= 1;
        if self.left == 0 {
            return Poll::Ready(None);
        }
        Poll::Pending
    }
}

/// Runs it until the log is empty.
async fn drain_with(mut consumer: Consumer, context: &Context) {
    while !is_drained(&*context.log).await {
        consumer.step().await;
    }
}

/// Drains the log, but dies at the given point after the start, which takes longer the
/// more events the database has. True if it got to the end.
pub async fn drain_until_crash(context: &Context, options: Options, point: usize) -> bool {
    let consumer = Consumer::open(context.clone(), options).await;
    let future = Box::pin(drain_with(consumer, context));
    CrashAt {
        future,
        left: point,
    }
    .await
    .is_some()
}

/// The same, but it can also die during the start.
pub async fn drain_until_early_crash(context: &Context, options: Options, point: usize) -> bool {
    let future = Box::pin(drain(context, options));
    CrashAt {
        future,
        left: point,
    }
    .await
    .is_some()
}

/// How often a run has to wait after the start.
pub async fn points(context: &Context, options: Options) -> usize {
    let consumer = Consumer::open(context.clone(), options).await;
    let mut run = CrashAt {
        future: Box::pin(drain_with(consumer, context)),
        left: usize::MAX,
    };
    (&mut run).await;
    usize::MAX - run.left
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Stored {
    pub uuid: Uuid,
    pub event: String,
    pub distinct_id: String,
    pub micros: String,
    pub properties: String,
    pub elements_chain: String,
    pub person_id: Uuid,
    pub person_properties: String,
    pub person_mode: String,
    pub group_0: String,
    pub session_id: String,
    pub historical_migration: bool,
}

impl Stored {
    pub fn properties(&self) -> Value {
        serde_json::from_str(&self.properties).unwrap()
    }

    pub fn person_properties(&self) -> Value {
        serde_json::from_str(&self.person_properties).unwrap()
    }
}

/// All rows as they are, without collapsing equal keys.
pub async fn stored(context: &Context, team: &Team) -> Vec<Stored> {
    context
        .clickhouse_read
        .statement(
            "SELECT uuid, event, distinct_id, toString(toUnixTimestamp64Micro(timestamp)) AS micros, \
             properties, elements_chain, person_id, person_properties, person_mode, group_0, \
             session_id, historical_migration \
             FROM events WHERE team_id = {team:Int64} ORDER BY timestamp, uuid",
        )
        .param("team", team.id)
        .rows()
        .await
        .unwrap()
}

/// Type and count.
pub async fn warnings(context: &Context, team: &Team) -> Vec<(String, i64)> {
    sqlx::query_as("SELECT type, count FROM ingestion_warnings WHERE team_id = $1 ORDER BY type")
        .bind(team.id)
        .fetch_all(&context.postgres)
        .await
        .unwrap()
}
