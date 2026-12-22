//! The whole way from the log to the lane's ClickHouse and Postgres.
#![allow(clippy::unwrap_used)]

mod support;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{
    AtomicUsize,
    Ordering::{Relaxed, SeqCst},
};
use std::time::Duration;

use app_core::log::{DurableLog, Start, Stream};
use app_ingest::Options;
use futures::StreamExt;
use rand::seq::SliceRandom;
use serde_json::{Value, json};
use support::disk::{DiskLog, DiskPersons, NamedLog, OpenLog};
use support::faults::{Fault, Faults};
use support::{
    Stored, World, append, drain, drain_until_crash, drain_until_early_crash, event, fast, stored,
    warnings, with_clickhouse, world,
};

/// Something of everything whose result could depend on doing it twice.
fn mixed(world: &World) -> Vec<app_core::event::CapturedEvent> {
    let team = &world.team;
    let agent = json!({"$cookieless_mode": true, "$raw_user_agent": "agent", "$host": "a.example",
        "$device_id": null, "$session_id": null});
    let cookieless = |name, id, n| event(team, name, id, n, &agent);
    let mut events = vec![
        event(
            team,
            "$pageview",
            "anon",
            0,
            &json!({"$browser": "Firefox", "$set": {"a": 1}}),
        ),
        cookieless("$pageview", "$posthog_cookieless", 1),
        event(
            team,
            "$identify",
            "user",
            2,
            &json!({"$anon_distinct_id": "anon"}),
        ),
        cookieless("$identify", "visitor", 3),
        event(
            team,
            "$identify",
            "another",
            4,
            &json!({"$anon_distinct_id": "user"}),
        ),
        cookieless("after", "$posthog_cookieless", 5),
        event(&world.other, "elsewhere", "user", 6, &json!({})),
        event(
            team,
            "old",
            "user",
            7,
            &json!({"$groups": {"company": "acme"}}),
        ),
        event(
            team,
            "older",
            "user",
            8,
            &json!({"$process_person_profile": false}),
        ),
        event(
            team,
            "$groupidentify",
            "user",
            9,
            &json!({"$group_type": "company",
            "$group_key": "acme", "$group_set": {"size": 5}}),
        ),
        // Not stored: sent again, not allowed, unknown project.
        event(
            team,
            "$pageview",
            "anon",
            0,
            &json!({"$browser": "Firefox", "$set": {"a": 1}}),
        ),
        event(
            team,
            "$create_alias",
            "user",
            10,
            &json!({"$process_person_profile": false}),
        ),
        event(team, "last", "user", 11, &json!({"$session_id": "s"})),
    ];
    // Three months, which ClickHouse stores on their own.
    events[7].timestamp -= chrono::Duration::days(40);
    events[8].timestamp -= chrono::Duration::days(80);
    let mut unknown = event(team, "unknown", "user", 12, &json!({}));
    unknown.token = "phc_nobody".into();
    events.push(unknown);
    // Merges only have to be refused if both persons exist.
    events.insert(0, event(team, "first", "another", 13, &json!({})));
    events
}

/// What must be there after [`mixed`], whatever happened on the way.
async fn check_mixed(world: &World, persons: &DiskPersons) {
    let rows = stored(&world.context, &world.team).await;
    let names: Vec<_> = rows.iter().map(|row| row.event.as_str()).collect();
    let expected = [
        "older",
        "old",
        "$pageview",
        "$pageview",
        "$identify",
        "$identify",
        "$identify",
        "after",
        "$groupidentify",
        "last",
        "first",
    ];
    assert_eq!(names, expected, "each event once");
    assert_eq!(stored(&world.context, &world.other).await.len(), 1);
    assert_eq!(persons.changes(), 12);

    let row = |name: &str, id: &str| {
        let found = rows
            .iter()
            .find(|row| row.event == name && row.distinct_id == id);
        found.unwrap_or_else(|| panic!("no {name} of {id}"))
    };
    let user = row("last", "user");
    assert_eq!(user.person_id, row("$pageview", "anon").person_id, "merged");
    assert_ne!(
        user.person_id,
        row("$identify", "another").person_id,
        "refused"
    );
    assert_eq!(row("old", "user").group_0, "acme");
    assert_eq!(row("older", "user").person_mode, "propertyless");
    let person: Value = serde_json::from_str(&user.person_properties).unwrap();
    assert_eq!(person["$initial_browser"], "Firefox");

    // The cookieless visitor: two ids, before and after the identify.
    let ids: Vec<_> = rows
        .iter()
        .filter(|row| row.distinct_id.starts_with("cookieless_"))
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0].distinct_id, ids[1].distinct_id);
    let identify = row("$identify", "visitor").properties();
    assert_eq!(identify["$anon_distinct_id"], ids[0].distinct_id.as_str());
    assert_eq!(
        identify["$session_id"],
        ids[0].session_id.as_str(),
        "one session"
    );
    let count: Vec<i32> = sqlx::query_scalar(
        "SELECT identifies FROM cookieless_visitors WHERE team_id = $1 ORDER BY identifies",
    )
    .bind(world.team.id)
    .fetch_all(&world.context.postgres)
    .await
    .unwrap();
    assert_eq!(count, [0, 1], "one identify");

    let expected = [
        ("cannot_merge_already_identified", 1),
        ("invalid_event_when_process_person_profile_is_false", 1),
    ];
    let expected = expected.map(|(name, count)| (name.to_owned(), count));
    assert_eq!(warnings(&world.context, &world.team).await, expected);
    let definitions: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM event_definitions WHERE project_id = $1 ORDER BY name COLLATE \"C\"",
    )
    .bind(world.team.project_id)
    .fetch_all(&world.context.postgres)
    .await
    .unwrap();
    let expected = [
        "$groupidentify",
        "$identify",
        "$pageview",
        "after",
        "first",
        "last",
        "old",
        "older",
    ];
    assert_eq!(definitions, expected);
}

async fn mixed_world() -> (World, Arc<DiskPersons>) {
    let mut world = world(|team| team.cookieless_enabled = true).await;
    let persons = Arc::new(DiskPersons::open(&world.directory.path().join("persons")).await);
    world.context.persons = persons.clone();
    append(&*world.context.log, &mixed(&world)).await;
    (world, persons)
}

#[tokio::test]
async fn every_kind_of_event_arrives() {
    let (world, persons) = mixed_world().await;
    drain(&world.context, fast()).await;
    check_mixed(&world, &persons).await;
}

/// The pipeline dies at a point where it waits for something, starts again, dies at
/// another point, and starts again. True if it got to the end before the first point.
async fn crash_at(point: usize, batch_events: usize) -> bool {
    let (world, persons) = mixed_world().await;
    let options = Options {
        batch_events,
        ..fast()
    };
    let finished = drain_until_crash(&world.context, options.clone(), point).await;
    if !finished {
        let next = rand::random_range(1..60);
        if next % 4 == 0 {
            drain_until_early_crash(&world.context, options.clone(), next).await;
        } else {
            drain_until_crash(&world.context, options.clone(), next).await;
        }
        drain(&world.context, options).await;
    }
    check_mixed(&world, &persons).await;
    finished
}

/// Tries every `step`th point of a run, on threads of their own.
fn crash_at_points(step: usize) {
    let runtime = || {
        let mut builder = tokio::runtime::Builder::new_current_thread();
        builder.enable_all().build().unwrap()
    };
    // One batch, and small ones, so that the crash also falls between and after others.
    for batch_events in [100, 5] {
        let points = runtime().block_on(async {
            let (world, persons) = mixed_world().await;
            let options = Options {
                batch_events,
                ..fast()
            };
            let points = support::points(&world.context, options).await;
            check_mixed(&world, &persons).await;
            points
        });
        // Runs differ a little in length.
        let end = points + points / 10;
        let next = AtomicUsize::new(rand::random_range(1..=step));
        let crashes = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| {
                    loop {
                        let point = next.fetch_add(step, Relaxed);
                        if point > end {
                            return;
                        }
                        if !runtime().block_on(crash_at(point, batch_events)) {
                            crashes.fetch_add(1, Relaxed);
                        }
                    }
                });
            }
        });
        let crashes = crashes.into_inner();
        println!("batches of {batch_events}: {points} points, {crashes} crashes");
        assert!(crashes > points * 7 / 10 / step, "too few crashes");
    }
}

#[test]
fn a_crash_at_any_point_changes_nothing() {
    crash_at_points(2);
}

#[test]
#[ignore = "takes minutes"]
fn a_crash_at_every_point_changes_nothing() {
    crash_at_points(1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clickhouse_can_fail_in_any_way() {
    let month = |days: i64| {
        let time = support::at(0) - chrono::Duration::days(days);
        time.format("%Y%m").to_string().parse().unwrap()
    };
    for faults in [
        vec![Fault::Unavailable, Fault::Unavailable, Fault::Error(252)],
        vec![Fault::NoAnswer, Fault::NoAnswer],
        vec![Fault::Partial { month: month(0) }],
        vec![
            Fault::Partial { month: month(40) },
            Fault::Partial { month: month(80) },
        ],
        vec![
            Fault::Partial { month: month(80) },
            Fault::NoAnswer,
            Fault::Error(241),
        ],
        // Longer than the time limit of the first attempt.
        vec![Fault::Slow(Duration::from_millis(1500))],
    ] {
        println!("{faults:?}");
        let (world, persons) = mixed_world().await;
        let proxy = Faults::start(&world.context.config.clickhouse.url, faults).await;
        let options = Options {
            insert_timeout: Duration::from_secs(1),
            ..fast()
        };
        drain(&with_clickhouse(&world.context, &proxy.url), options).await;
        assert_eq!(proxy.left(), 0);
        check_mixed(&world, &persons).await;
    }
}

/// Rows of a large person can be far larger than the events.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_batch_can_need_several_inserts() {
    let one = async |point: Option<usize>| {
        let world = world(|_| {}).await;
        let large = json!({"$set": {"large": "x".repeat(50_000)}});
        let mut events = vec![event(&world.team, "e", "user", 0, &large)];
        events.extend((1..60).map(|n| event(&world.team, "e", "user", n, &json!({}))));
        append(&*world.context.log, &events).await;
        let options = Options {
            insert_bytes: 500_000,
            ..fast()
        };
        if let Some(point) = point {
            drain_until_crash(&world.context, options.clone(), point).await;
        }
        // With other limits, as if the rows had another size by now.
        let options = Options {
            insert_bytes: rand::random_range(150_000..1_000_000),
            ..options
        };
        drain(&world.context, options).await;
        assert_eq!(stored(&world.context, &world.team).await.len(), 60);
    };
    one(None).await;
    let points = futures::stream::iter((3..60).step_by(3));
    points
        .for_each_concurrent(6, |point| one(Some(point)))
        .await;
}

/// Everything is done twice, because the process always dies before the commit.
#[tokio::test]
async fn only_the_commit_is_missing() {
    let (mut world, persons) = mixed_world().await;
    let log = NamedLog::default();
    world.context.log = Arc::new(log.clone());
    append(&log, &mixed(&world)).await;
    log.holds_commits.store(true, SeqCst);
    for _ in 0..3 {
        let run = tokio::time::timeout(Duration::from_secs(1), drain(&world.context, fast()));
        assert!(run.await.is_err());
        assert_eq!(stored(&world.context, &world.other).await.len(), 1);
    }
    log.holds_commits.store(false, SeqCst);
    drain(&world.context, fast()).await;
    check_mixed(&world, &persons).await;
}

/// The log can be moved back after a restore and then prepare the same range again.
/// What was decided about it before does not count.
#[tokio::test]
async fn an_old_plan_is_not_used_again() {
    let world = world(|_| {}).await;
    let log = &world.context.log;
    let mirror = app_core::log::Consumer::Mirror;
    // Keeps the records.
    log.register(Stream::Events, mirror, Start::Oldest)
        .await
        .unwrap();
    append(
        &**log,
        &[event(&world.team, "e", "d", 0, &json!({"$set": {"a": 1}}))],
    )
    .await;
    drain(&world.context, fast()).await;
    let path = world.directory.path().join("ingest/batch");
    let old = std::fs::read(&path).unwrap();
    assert!(!old.is_empty());
    let ingest = app_core::log::Consumer::Ingest;
    let mut prepared = 0;
    // The range is prepared and has no new plan yet only for a moment.
    for point in (1..15).cycle().take(60) {
        log.reset(Stream::Events, ingest, Start::Oldest)
            .await
            .unwrap();
        std::fs::write(&path, &old).unwrap();
        drain_until_crash(&world.context, fast(), point).await;
        let position = log.position(Stream::Events, ingest).await.unwrap();
        if position.prepared.is_some() {
            prepared += 1;
            assert_ne!(std::fs::read(&path).unwrap(), old, "point {point}");
        }
    }
    println!("{prepared} crashes with a prepared batch");
    assert!(prepared > 0);
}

/// Settings can change while a batch waits to be done again.
#[tokio::test]
async fn an_interrupted_batch_keeps_its_decisions() {
    let (world, persons) = mixed_world().await;
    // Dies while the insert is on its way.
    let faults = Faults::start(
        &world.context.config.clickhouse.url,
        [Fault::Slow(Duration::from_secs(60))],
    )
    .await;
    let slow = with_clickhouse(&world.context, &faults.url);
    let run = tokio::time::timeout(Duration::from_secs(3), drain(&slow, fast()));
    assert!(run.await.is_err());
    assert_eq!(faults.left(), 0, "the insert was sent");
    let mut changed = world.team.clone();
    changed.person_processing_opt_out = true;
    changed.cookieless_enabled = false;
    changed.drop_events_older_than_seconds = Some(1);
    let mut context = world.context.clone();
    context.teams = app_core::testing::context_with(vec![changed]).teams;
    drain(&context, fast()).await;
    check_mixed(&world, &persons).await;
}

/// Clients send again, the log loses records, processes die, and ClickHouse fails,
/// all at random. Each event is there once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_lost_or_doubled() {
    let round = async |round: u32| {
        let mut world = world(|_| {}).await;
        let log = NamedLog::default();
        world.context.log = Arc::new(log.clone());
        let persons = DiskPersons::open(&world.directory.path().join("persons")).await;
        world.context.persons = Arc::new(persons);
        let kinds = [
            Fault::Unavailable,
            Fault::NoAnswer,
            Fault::Error(252),
            Fault::Slow(Duration::from_millis(30)),
        ];
        let faults = (0..5).map(|_| kinds[rand::random_range(0..4)].clone());
        let proxy = Faults::start(&world.context.config.clickhouse.url, faults).await;
        let context = with_clickhouse(&world.context, &proxy.url);
        let mut lost = HashSet::new();
        for part in 0..6_u32 {
            let ids = (0..300).map(|n| part * 200 + n);
            // The last 100 of each part come again in the next one, and some at once.
            let mut events: Vec<_> = ids
                .flat_map(|n| std::iter::repeat_n(n, if n % 7 == 0 { 2 } else { 1 }))
                .map(|n| {
                    let person = format!("p{}", n % 13);
                    event(
                        &world.team,
                        &format!("e{}", n % 3),
                        &person,
                        n,
                        &json!({"n": n}),
                    )
                })
                .collect();
            events.shuffle(&mut rand::rng());
            let first = log.bounds(Stream::Events).await.unwrap().end;
            append(&log, &events).await;
            if part == 5 {
                // An event that is not sent again.
                let at = events
                    .iter()
                    .position(|e| e.uuid.as_u128() as u32 == 1299)
                    .unwrap();
                log.log.lose(Stream::Events, first + at as u64);
                lost.insert(1299);
            }
            let options = Options {
                batch_events: rand::random_range(20..400),
                ..fast()
            };
            for _ in 0..rand::random_range(0..4) {
                let point = rand::random_range(1..80);
                drain_until_crash(&context, options.clone(), point).await;
            }
        }
        drain(&context, fast()).await;
        let mut count: BTreeMap<u32, u32> = BTreeMap::new();
        for row in stored(&world.context, &world.team).await {
            assert_eq!(row.properties()["n"], row.uuid.as_u128() as u32);
            *count.entry(row.uuid.as_u128() as u32).or_default() += 1;
        }
        let expected: BTreeMap<u32, u32> = (0..1300)
            .filter(|n| !lost.contains(n))
            .map(|n| (n, 1))
            .collect();
        assert_eq!(count, expected, "round {round}");
    };
    futures::stream::iter(0..12)
        .for_each_concurrent(4, round)
        .await;
}

/// Ends when the test that started it kills it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "started by the test below"]
async fn child() {
    let directory: std::path::PathBuf = std::env::var("CHILD_DIRECTORY").unwrap().into();
    let id = std::env::var("CHILD_TEAM").unwrap().parse().unwrap();
    let mut team = app_core::testing::team(id);
    team.cookieless_enabled = true;
    team.project_id = app_core::ids::ProjectId(1_000_000_000 + id);
    let mut context = app_core::testing::context_with(vec![team]);
    let mut config = (*context.config).clone();
    config.data_dir = directory.clone();
    context.config = Arc::new(config);
    let (log, id) = DiskLog::open(&directory.join("log"));
    context.log = Arc::new(OpenLog(log, id));
    context.persons = Arc::new(DiskPersons::open(&directory.join("persons")).await);
    drain(&context, small()).await;
    println!("done");
}

fn small() -> Options {
    Options {
        batch_events: 40,
        ..fast()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn kill_9_at_any_time_changes_nothing() {
    const EVENTS: u32 = 2000;
    let round = async |_| {
        let world = world(|team| team.cookieless_enabled = true).await;
        let cookieless = json!({"$cookieless_mode": true, "$raw_user_agent": "a", "$host": "h"});
        let events: Vec<_> = (0..EVENTS)
            .map(|n| match n % 10 {
                0 => event(&world.team, "c", "$posthog_cookieless", n, &cookieless),
                5 if n % 100 == 5 => {
                    event(&world.team, "$identify", &format!("c{n}"), n, &cookieless)
                }
                1 => {
                    let source = json!({"$anon_distinct_id": format!("p{}", n % 70)});
                    event(
                        &world.team,
                        "$identify",
                        &format!("u{}", n % 50),
                        n,
                        &source,
                    )
                }
                _ => event(
                    &world.team,
                    "e",
                    &format!("p{}", n % 70),
                    n,
                    &json!({"$set": {"n": n}}),
                ),
            })
            .collect();
        let records: Vec<_> = events
            .iter()
            .map(|e| app_core::event::LogRecord::encode(e).unwrap())
            .collect();
        let directory = world.directory.path();
        DiskLog::create(&directory.join("log"), &records);
        let start = || {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "child", "--ignored", "--nocapture"])
                .env("CHILD_DIRECTORY", directory)
                .env("CHILD_TEAM", world.team.id.to_string())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        };
        let mut kills = 0;
        loop {
            let mut child = start();
            // The last one may finish, so that the test ends.
            let time = if kills < 40 {
                rand::random_range(40..400)
            } else {
                60_000
            };
            let end = tokio::time::Instant::now() + Duration::from_millis(time);
            let mut status = child.try_wait().unwrap();
            while status.is_none() && tokio::time::Instant::now() < end {
                tokio::time::sleep(Duration::from_millis(5)).await;
                status = child.try_wait().unwrap();
            }
            if let Some(status) = status {
                assert!(status.success());
                break;
            }
            // SIGKILL
            child.kill().unwrap();
            child.wait().unwrap();
            assert!(kills < 40, "it does not finish");
            kills += 1;
        }
        println!("killed {kills} times");
        assert!(kills > 3);
        let rows = stored(&world.context, &world.team).await;
        let unique: HashSet<_> = rows.iter().map(|row| row.uuid).collect();
        assert_eq!(
            (rows.len(), unique.len()),
            (EVENTS as usize, EVENTS as usize)
        );
        // The same persons as without any crash.
        let calm = DiskPersons::open(&directory.join("persons")).await;
        assert_eq!(calm.batches(), EVENTS as usize / 40, "each batch once");
        let identifies: i32 = sqlx::query_scalar(
            "SELECT max(identifies) FROM cookieless_visitors WHERE team_id = $1",
        )
        .bind(world.team.id)
        .fetch_one(&world.context.postgres)
        .await
        .unwrap();
        assert_eq!(identifies, 20);
    };
    futures::stream::iter(0..3)
        .for_each_concurrent(3, round)
        .await;
}

/// What capture makes of the requests in `fixtures/sdk`.
fn fixtures() -> Vec<Value> {
    fn files(directory: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files(&path, found);
            } else {
                found.push(path);
            }
        }
    }
    let mut paths = vec![];
    files(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sdk/http"),
        &mut paths,
    );
    paths.sort();
    let mut events = vec![];
    for path in paths {
        let text = std::fs::read_to_string(path).unwrap();
        // One has half of a pair, which this parser refuses. See `strange_text`.
        let text = text.replace("\"\\ud83d\"", "\"\\ufffd\"");
        let fixture: Value = serde_json::from_str(&text).unwrap();
        for expected in fixture["expected_events"].as_array().into_iter().flatten() {
            let name = &expected["event"]["event"];
            if expected["event"]["data"].is_object() && name != "$snapshot_items" {
                events.push(expected["event"].clone());
            }
        }
    }
    events
}

#[tokio::test]
async fn events_of_the_real_sdks() {
    let world = world(|team| team.cookieless_enabled = true).await;
    let fixtures = fixtures();
    assert!(fixtures.len() > 150, "{}", fixtures.len());
    let mut sent = HashMap::new();
    for (n, fixture) in fixtures.iter().enumerate() {
        let mut properties = fixture["data"]["properties"].clone();
        if !properties.is_object() {
            properties = json!({});
        }
        let text = |key: &str| fixture[key].as_str().unwrap_or_default().to_owned();
        let mut event = event(
            &world.team,
            &text("event"),
            &text("distinct_id"),
            n as u32,
            &properties,
        );
        event.timestamp = text("timestamp").parse().unwrap_or(event.timestamp);
        event.ip = text("ip").parse().ok();
        sent.insert(event.uuid, (event, properties));
    }
    let events: Vec<_> = sent.values().map(|(event, _)| event.clone()).collect();
    append(&*world.context.log, &events).await;
    drain(&world.context, fast()).await;
    let rows: HashMap<_, Stored> = stored(&world.context, &world.team)
        .await
        .into_iter()
        .map(|row| (row.uuid, row))
        .collect();
    let mut missing = BTreeMap::new();
    for (uuid, (event, properties)) in &sent {
        let Some(row) = rows.get(uuid) else {
            *missing.entry(event.event.clone()).or_insert(0) += 1;
            continue;
        };
        assert_eq!(row.event, event.event);
        assert_eq!(row.micros, event.timestamp.timestamp_micros().to_string());
        let found = row.properties();
        for (key, value) in properties.as_object().unwrap() {
            let changed = [
                "$set",
                "$set_once",
                "$unset",
                "$process_person_profile",
                "$elements",
                "$elements_chain",
                "$ip",
                "$session_id",
                "$device_id",
                "$heatmap_data",
                "$raw_user_agent",
                "$anon_distinct_id",
                "$cookieless_extra",
            ];
            if !changed.contains(&key.as_str()) {
                assert_eq!(&found[key], value, "{key} of {}", event.event);
            }
        }
    }
    println!(
        "{} of {} stored, without: {missing:?}",
        rows.len(),
        sent.len()
    );
    let allowed = ["$$heatmap", "$$client_ingestion_warning"];
    // Cookieless events of the fixtures come from other days or lack the browser.
    let cookieless = sent.iter().filter(|(uuid, (event, properties))| {
        !rows.contains_key(*uuid)
            && !allowed.contains(&event.event.as_str())
            && properties["$cookieless_mode"] == true
    });
    let cookieless = cookieless.count();
    let other: i32 = missing
        .iter()
        .filter(|(name, _)| !allowed.contains(&name.as_str()))
        .map(|(_, n)| n)
        .sum();
    assert_eq!(other as usize, cookieless, "{missing:?}");
}

/// Text that ClickHouse or Postgres does not like must not hold anything up.
#[tokio::test]
async fn strange_text_does_no_harm() {
    let world = world(|_| {}).await;
    let mut events = vec![];
    for (n, text) in [
        r#"{"n":0,"a":"\ud83d","b":"kept"}"#.to_owned(),
        r#"{"n":1,"a":1e400,"b":"kept"}"#.into(),
        r#"{"n":2,"a":"\u0000","\u0000":1,"$set":{"\u0000":"\u0000"},"b":"kept"}"#.into(),
        r#"{"n":3,"b":"first","b":"kept"}"#.into(),
        format!(
            r#"{{"n":4,"a":{}{},"b":"kept"}}"#,
            "[".repeat(3000),
            "]".repeat(3000)
        ),
        r#"{"n":5,"a":123456789012345678901234567890,"b":"kept"}"#.into(),
        r#"{"n":6,"$set":{"a":1e400,"c":"\udc00"},"$groups":{"\u0000":"\u0000"},"b":"kept"}"#
            .into(),
    ]
    .into_iter()
    .enumerate()
    {
        let mut event = event(&world.team, "e\0", "d\0", n as u32, &json!({}));
        event.properties = serde_json::value::RawValue::from_string(text).unwrap();
        events.push(event);
    }
    // Times at the ends of what a client can send.
    for (n, time) in [(10, "0001-01-01T00:00:00Z"), (11, "9999-12-31T23:59:59Z")] {
        let mut event = event(&world.team, "time", "d", n, &json!({"n": n, "b": "kept"}));
        event.timestamp = time.parse().unwrap();
        events.push(event);
    }
    append(&*world.context.log, &events).await;
    world
        .context
        .log
        .append(Stream::Events, vec!["\x09new".into()])
        .await
        .unwrap();
    drain(&world.context, fast()).await;
    let read = world
        .context
        .clickhouse_read
        .statement(
            "SELECT JSONExtractInt(properties, 'n') AS n, JSONExtractString(properties, 'b') AS b \
                    FROM events WHERE team_id = {team:Int64} ORDER BY n",
        )
        .param("team", world.team.id);
    let rows: Vec<Value> = read.rows().await.unwrap();
    let kept = rows.iter().filter(|row| row["b"] == "kept");
    assert_eq!(kept.count(), events.len(), "{rows:?}");
    let unreadable = world.directory.path().join("ingest/unreadable");
    let files: Vec<_> = std::fs::read_dir(unreadable)
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1);
    assert_eq!(std::fs::read(&files[0]).unwrap(), b"\x09new");
}

#[tokio::test]
async fn live_events_only_for_readers() {
    let world = world(|_| {}).await;
    append(
        &*world.context.log,
        &[event(&world.team, "unseen", "d", 0, &json!({}))],
    )
    .await;
    drain(&world.context, fast()).await;
    let mut reader = world.context.live.subscribe();
    append(
        &*world.context.log,
        &[event(&world.team, "seen", "d", 1, &json!({"a": 1}))],
    )
    .await;
    drain(&world.context, fast()).await;
    let live = reader.recv().await.unwrap();
    assert_eq!(
        (live.team_id, &*live.event, &*live.distinct_id),
        (world.team.id, "seen", "d")
    );
    assert!(live.properties.contains("\"a\":1"));
    assert!(reader.is_empty());
}

/// An event that the client sends again days later is one event for exact queries.
#[tokio::test]
async fn late_repeats_collapse_in_the_table() {
    let mut world = world(|_| {}).await;
    let mut config = (*world.context.config).clone();
    // The smallest window, which has 1,000 events.
    config.cache_bytes = 0;
    world.context.config = Arc::new(config);
    let mut events: Vec<_> = (0..2500)
        .map(|n| event(&world.team, "e", "d", n, &json!({"n": n})))
        .collect();
    let mut again = events.swap_remove(0);
    append(&*world.context.log, &[again.clone()]).await;
    append(&*world.context.log, &events).await;
    again.received_at += chrono::Duration::hours(1);
    let received = again.received_at.timestamp_micros();
    append(&*world.context.log, &[again]).await;
    // ClickHouse already drops repeats inside one insert.
    let options = Options {
        batch_events: 2500,
        ..fast()
    };
    drain(&world.context, options).await;
    let exact = world
        .context
        .clickhouse_read
        .statement("SELECT count(), max(version) FROM events FINAL WHERE team_id = {team:Int64}")
        .param("team", world.team.id);
    let exact = exact.execute().await.unwrap();
    // The second one was let through, and took the place of the first.
    assert_eq!(exact, format!("2500\t{received}\n"));
}
