//! What happens when the team directory does not know a team, or cannot say.
#![allow(clippy::unwrap_used)]

mod support;

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::log::{Consumer as Name, DurableLog, Start, Stream};
use app_core::teams::{Team, TeamDirectory};
use app_ingest::{Consumer, Options};
use async_trait::async_trait;
use chrono::Utc;
use serde_json::json;
use support::disk::{DiskPersons, NamedLog};
use support::server::Server;
use support::{World, append, drain, drain_until_crash, event, fast, is_drained, stored, world};
use tokio::time::Instant;

struct Teams {
    inner: Arc<dyn TeamDirectory>,
    /// Tokens whose lookup fails.
    broken: Mutex<HashSet<String>>,
    /// Until then all are unknown, as in a cache that is out of date.
    stale_until: Instant,
}

#[async_trait]
impl TeamDirectory for Teams {
    async fn by_token(&self, token: &str) -> Result<Option<Arc<Team>>, ApiError> {
        if self.broken.lock().unwrap().contains(token) {
            return Err(ApiError::internal("broken on purpose"));
        }
        if Instant::now() < self.stale_until {
            return Ok(None);
        }
        self.inner.by_token(token).await
    }

    async fn by_id(&self, id: TeamId) -> Result<Option<Arc<Team>>, ApiError> {
        self.inner.by_id(id).await
    }
}

fn teams(world: &mut World, stale: Duration) -> Arc<Teams> {
    let teams = Arc::new(Teams {
        inner: world.context.teams.clone(),
        broken: Mutex::default(),
        stale_until: Instant::now() + stale,
    });
    world.context.teams = teams.clone();
    teams
}

fn impatient() -> Options {
    Options {
        patience: Duration::from_millis(100),
        ..fast()
    }
}

fn parked_files(context: &Context) -> usize {
    let directory = context.config.data_dir.join("ingest/parked");
    std::fs::read_dir(directory).map_or(0, Iterator::count)
}

/// Until the parked events are stored too.
async fn settle(world: &World) {
    let work = async {
        let mut consumer = Consumer::open(world.context.clone(), impatient()).await;
        while !is_drained(&*world.context.log).await || parked_files(&world.context) > 0 {
            consumer.step().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), work)
        .await
        .expect("parked events are not worked off");
}

/// Both teams get events with the numbers `n`, whose person keeps the last one.
async fn send(world: &World, n: std::ops::Range<u32>) {
    let events: Vec<_> = n
        .flat_map(|n| {
            let properties = json!({"$set": {"last": n}, "n": n});
            [&world.team, &world.other].map(|team| event(team, "e", "d", n, &properties))
        })
        .collect();
    append(&*world.context.log, &events).await;
}

async fn numbers(context: &Context, team: &Team) -> Vec<u64> {
    let rows = stored(context, team).await;
    let number = |row: &support::Stored| {
        // In order: each event sees the person as it was then.
        let person: serde_json::Value = serde_json::from_str(&row.person_properties).unwrap();
        let n = row.properties()["n"].as_u64().unwrap();
        assert_eq!(person["last"], n);
        n
    };
    rows.iter().map(number).collect()
}

async fn broken_world() -> (World, Arc<Teams>, Arc<DiskPersons>) {
    let mut world = world(|_| {}).await;
    let persons = Arc::new(DiskPersons::open(&world.directory.path().join("persons")).await);
    world.context.persons = persons.clone();
    let teams = teams(&mut world, Duration::ZERO);
    let token = world.team.api_token.clone();
    teams.broken.lock().unwrap().insert(token);
    (world, teams, persons)
}

#[tokio::test]
async fn a_team_that_cannot_be_looked_up_holds_up_nobody_else() {
    let (world, teams, persons) = broken_world().await;
    send(&world, 0..10).await;
    drain(&world.context, impatient()).await;
    // Also after a restart, and with events that were sent again.
    send(&world, 5..20).await;
    drain(&world.context, impatient()).await;
    let all: Vec<_> = (0..20).collect();
    assert_eq!(numbers(&world.context, &world.other).await, all);
    assert!(stored(&world.context, &world.team).await.is_empty());
    assert_eq!(parked_files(&world.context), 2);
    let metrics = app_ingest::metrics(&*world.context.log).await;
    assert_eq!(metrics.events_parked, 25);
    assert!(metrics.errors["teams"] > 0);
    assert_eq!(metrics.events_skipped.get("unknown_token"), None);

    teams.broken.lock().unwrap().clear();
    // These come after the parked ones, though they could be looked up at once.
    send(&world, 20..30).await;
    settle(&world).await;
    let all: Vec<_> = (0..30).collect();
    assert_eq!(numbers(&world.context, &world.team).await, all);
    assert_eq!(numbers(&world.context, &world.other).await, all);
    assert_eq!(persons.changes(), 60, "each event once");
    let metrics = app_ingest::metrics(&*world.context.log).await;
    assert_eq!(metrics.events_parked, 0);
}

/// Dies while events are set aside, and again while they are worked off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parked_events_survive_crashes() {
    let mut crashes = BTreeMap::new();
    let first = rand::random_range(1..4);
    for point in (first..70).step_by(3) {
        let (world, teams, persons) = broken_world().await;
        send(&world, 0..10).await;
        let is_done = drain_until_crash(&world.context, impatient(), point).await;
        *crashes.entry(is_done).or_insert(0) += 1;
        drain(&world.context, impatient()).await;
        assert_eq!(parked_files(&world.context), 1);
        teams.broken.lock().unwrap().clear();
        for _ in 0..2 {
            let options = Options {
                batch_events: 4,
                ..impatient()
            };
            // Something in the log, so that it does not end at once.
            send(&world, 10..12).await;
            drain_until_crash(&world.context, options, rand::random_range(1..50)).await;
        }
        settle(&world).await;
        let all: Vec<_> = (0..12).collect();
        assert_eq!(numbers(&world.context, &world.team).await, all, "{point}");
        assert_eq!(numbers(&world.context, &world.other).await, all, "{point}");
        assert_eq!(persons.changes(), 24, "point {point}");
    }
    println!("{crashes:?}");
    assert!(crashes.get(&false).is_some_and(|crashes| *crashes > 5));
}

/// Dies at each point of working off the parked events.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_crash_while_parked_events_are_stored() {
    for point in 1..30 {
        let (world, teams, persons) = broken_world().await;
        send(&world, 0..5).await;
        drain(&world.context, impatient()).await;
        assert_eq!(parked_files(&world.context), 1);
        teams.broken.lock().unwrap().clear();
        // The parked ones come first.
        send(&world, 5..6).await;
        drain_until_crash(&world.context, impatient(), point).await;
        settle(&world).await;
        let all: Vec<_> = (0..6).collect();
        assert_eq!(numbers(&world.context, &world.team).await, all, "{point}");
        assert_eq!(persons.changes(), 12, "point {point}");
    }
}

/// The lookup works again, but the parked events are not looked at yet.
#[tokio::test]
async fn new_events_wait_behind_the_parked_ones() {
    let (world, teams, _) = broken_world().await;
    let options = Options {
        retry: Duration::from_secs(3),
        ..impatient()
    };
    let mut consumer = Consumer::open(world.context.clone(), options).await;
    for n in 0..2 {
        send(&world, n..n + 1).await;
        consumer.step().await;
    }
    teams.broken.lock().unwrap().clear();
    send(&world, 2..5).await;
    consumer.step().await;
    assert!(is_drained(&*world.context.log).await);
    assert!(stored(&world.context, &world.team).await.is_empty());
    assert_eq!(stored(&world.context, &world.other).await.len(), 5);
    settle(&world).await;
    let all: Vec<_> = (0..5).collect();
    assert_eq!(numbers(&world.context, &world.team).await, all);
}

/// The directory can miss a new team for a second.
#[tokio::test]
async fn the_first_events_of_a_new_team_are_not_dropped() {
    let mut world = world(|_| {}).await;
    teams(&mut world, Duration::from_secs(1));
    let mut first = event(&world.team, "first", "d", 0, &json!({}));
    first.received_at = Utc::now();
    append(&*world.context.log, &[first]).await;
    drain(&world.context, fast()).await;
    assert_eq!(stored(&world.context, &world.team).await.len(), 1);
}

#[tokio::test]
async fn wrong_tokens_do_not_slow_the_others_down() {
    let world = world(|_| {}).await;
    let mut consumer = Consumer::open(world.context.clone(), fast()).await;
    let mut times = vec![];
    for n in 0..4 {
        let mut wrong = event(&world.team, "wrong", "d", n, &json!({}));
        wrong.token = "phc_wrong".into();
        wrong.received_at = Utc::now();
        if n == 3 {
            // Old events of any wrong token need no second look.
            wrong.token = "phc_other".into();
            wrong.received_at -= chrono::Duration::hours(1);
        }
        let good = event(&world.team, "good", "d", 10 + n, &json!({}));
        append(&*world.context.log, &[wrong, good]).await;
        let started = Instant::now();
        consumer.step().await;
        times.push(started.elapsed());
    }
    assert!(times[0] >= Duration::from_millis(1500), "{times:?}");
    let rest: Duration = times[1..].iter().sum();
    assert!(rest < Duration::from_millis(1400), "{times:?}");
    assert_eq!(stored(&world.context, &world.team).await.len(), 4);
}

/// If all of Postgres is away, the log is the place to wait.
#[tokio::test]
async fn nothing_is_parked_while_postgres_is_away() {
    let (world, ..) = broken_world().await;
    send(&world, 0..5).await;
    let mut context = world.context.clone();
    context.postgres = sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(Duration::from_millis(200))
        .connect_lazy("postgres://nobody@127.0.0.1:9/none")
        .unwrap();
    let run = tokio::time::timeout(Duration::from_secs(2), drain(&context, impatient()));
    assert!(run.await.is_err());
    assert_eq!(parked_files(&world.context), 0);
    assert!(!is_drained(&*context.log).await);
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let to = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy(&path, &to);
        } else {
            std::fs::copy(&path, &to).unwrap();
        }
    }
}

/// Events were set aside before the backup, after it, and until the end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs Docker"]
async fn parked_events_survive_a_restore() {
    let server = Server::start(22614, "2g", "2").await;
    let (mut world, teams, _) = broken_world().await;
    let set_broken = |is_broken: bool| {
        let mut broken = teams.broken.lock().unwrap();
        broken.clear();
        if is_broken {
            broken.insert(world.team.api_token.clone());
        }
    };
    let log = NamedLog::default();
    // Keeps the records that ingestion has passed.
    log.register(Stream::Events, Name::Mirror, Start::Oldest)
        .await
        .unwrap();
    let live = server.database("live").await;
    world.context.log = Arc::new(log.clone());
    world.context.clickhouse = live.clone();
    world.context.clickhouse_read = live;
    let data = world.directory.path().to_owned();
    send(&world, 0..5).await;
    drain(&world.context, impatient()).await;

    // The backup.
    let backup = tempfile::tempdir().unwrap();
    copy(
        &data.join("ingest/parked"),
        &backup.path().join("ingest/parked"),
    );
    std::fs::copy(data.join("persons"), backup.path().join("persons")).unwrap();
    let position = log.position(Stream::Events, Name::Ingest).await.unwrap();
    let mut restored = vec![];
    for name in ["all_restored", "log_kept"] {
        let database = server.database(name).await;
        let fill = "INSERT INTO events SELECT * FROM live.events";
        database.statement(fill).execute().await.unwrap();
        restored.push(database);
    }

    // Later: some are worked off, some are new.
    send(&world, 5..10).await;
    drain(&world.context, impatient()).await;
    assert_eq!(parked_files(&world.context), 2);
    set_broken(false);
    settle(&world).await;
    set_broken(true);
    send(&world, 10..15).await;
    drain(&world.context, impatient()).await;
    assert_eq!(parked_files(&world.context), 1);
    set_broken(false);

    // The databases come back from the backup. The log and the files stay, together
    // with the files of the backup, and the log is moved back.
    let clickhouse = restored.pop().unwrap();
    copy(&backup.path().join("ingest"), &data.join("ingest"));
    assert_eq!(parked_files(&world.context), 2);
    std::fs::copy(backup.path().join("persons"), data.join("persons")).unwrap();
    let persons = Arc::new(DiskPersons::open(&data.join("persons")).await);
    world.context.persons = persons.clone();
    world.context.clickhouse = clickhouse.clone();
    world.context.clickhouse_read = clickhouse;
    log.reset(Stream::Events, Name::Ingest, Start::At(position.committed))
        .await
        .unwrap();
    settle(&world).await;
    let all: Vec<_> = (0..15).collect();
    assert_eq!(numbers(&world.context, &world.team).await, all);
    assert_eq!(numbers(&world.context, &world.other).await, all);
    assert_eq!(persons.changes(), 30, "each event once");

    // Everything comes back from the backup, to a new directory. The log has a new id,
    // and other records at the offsets of the parked ones.
    let clickhouse = restored.pop().unwrap();
    let mut config = (*world.context.config).clone();
    config.data_dir = backup.path().to_owned();
    world.context.config = Arc::new(config);
    let persons = Arc::new(DiskPersons::open(&backup.path().join("persons")).await);
    world.context.persons = persons.clone();
    world.context.clickhouse = clickhouse.clone();
    world.context.clickhouse_read = clickhouse;
    world.context.log = Arc::new(NamedLog::default());
    send(&world, 20..25).await;
    settle(&world).await;
    let all: Vec<_> = (0..5).chain(20..25).collect();
    assert_eq!(numbers(&world.context, &world.team).await, all);
    assert_eq!(numbers(&world.context, &world.other).await, all);
    assert_eq!(persons.changes(), 20, "each event once");
}
