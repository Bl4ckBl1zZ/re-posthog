//! The whole way from the log to the lane's ClickHouse and Postgres.
#![allow(clippy::unwrap_used)]

mod support;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{
    AtomicUsize,
    Ordering::{Relaxed, SeqCst},
};
use std::time::{Duration, Instant};

use app_core::event::CapturedEvent;
use app_core::log::{DurableLog, Start, Stream};
use app_ingest::{Consumer, Options};
use futures::StreamExt;
use rand::seq::SliceRandom;
use serde_json::{Value, json};
use support::disk::{DiskLog, DiskPersons, NamedLog, OpenLog};
use support::faults::{Fault, Faults};
use support::persons::FlakyPersons;
use support::{
    Stored, World, append, drain, drain_until_crash, drain_until_early_crash, event, fast,
    is_drained, stored, warnings, with_clickhouse, world,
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

/// Each event has a copy of its person. Without a limit, many events of one large person make
/// everybody wait until gigabytes of copies are stored.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_events_of_a_large_person_take_little_room() {
    let one = async |point: Option<usize>| {
        let world = world(|_| {}).await;
        let large = json!({"$set": {"large": "x".repeat(50_000), "plan": "pro", "last": 0}});
        let mut events = vec![event(&world.team, "e", "user", 0, &large)];
        events.extend((1..300).map(|n| {
            let set = json!({"$set": {"last": n}});
            event(&world.team, "e", "user", n, &set)
        }));
        events.extend((300..305).map(|n| event(&world.other, "e", "user", n, &json!({}))));
        append(&*world.context.log, &events).await;
        let options = Options {
            insert_bytes: 500_000,
            person_bytes: 1_000_000,
            ..fast()
        };
        if let Some(point) = point {
            drain_until_crash(&world.context, options.clone(), point).await;
        }
        drain(&world.context, options).await;
        let rows = stored(&world.context, &world.team).await;
        assert_eq!(rows.len(), 300);
        for (n, row) in rows.iter().enumerate() {
            let shown: Value = serde_json::from_str(&row.person_properties).unwrap();
            assert_eq!((&shown["last"], &shown["plan"]), (&json!(n), &json!("pro")));
            assert_eq!(shown["large"].is_string(), n < 20, "event {n}");
        }
        assert_eq!(stored(&world.context, &world.other).await.len(), 5);
        // The person itself has everything.
        let person = world.context.persons.person(world.team.id, "user").await;
        let properties = person.unwrap().unwrap().properties;
        assert_eq!(properties["last"], 299);
        assert_eq!(properties["large"].as_str().unwrap().len(), 50_000);
    };
    let before = app_ingest::metrics(&NamedLog::default()).await;
    one(None).await;
    let after = app_ingest::metrics(&NamedLog::default()).await;
    // Other tests can run in this process.
    assert!(after.events_shortened - before.events_shortened >= 280);
    let points = futures::stream::iter((3..60).step_by(3));
    points
        .for_each_concurrent(6, |point| one(Some(point)))
        .await;
}

/// Sends `each` events of one person every tenth of a second, `parts` times. Beside them another
/// project has one event a second. Returns how long each of these waited, once all are stored.
async fn send_stream(world: &World, parts: u32, each: u32) -> Vec<Duration> {
    let person = json!({"$set": {"text": "x".repeat(20_000)}});
    append(
        &*world.context.log,
        &[event(&world.team, "start", "login", 0, &person)],
    )
    .await;
    let mut sent: Vec<Instant> = vec![];
    let mut waited: Vec<Duration> = vec![];
    let mut ticks = tokio::time::interval(Duration::from_millis(100));
    for part in 0..parts {
        ticks.tick().await;
        let events = (1..=each).map(|n| {
            let n = part * each + n;
            event(
                &world.team,
                "failed",
                "login",
                n,
                &json!({"$set": {"last": n}}),
            )
        });
        let mut events: Vec<_> = events.collect();
        if part % 10 == 0 {
            events.push(event(&world.other, "e", "user", part, &json!({})));
            sent.push(Instant::now());
        }
        append(&*world.context.log, &events).await;
        if part % 5 == 0 {
            let count = stored(&world.context, &world.other).await.len();
            let new = &sent[waited.len()..count];
            waited.extend(new.iter().map(Instant::elapsed));
        }
    }
    while waited.len() < sent.len() {
        assert!(sent[waited.len()].elapsed() < Duration::from_secs(30));
        tokio::time::sleep(Duration::from_millis(100)).await;
        let count = stored(&world.context, &world.other).await.len();
        let new = &sent[waited.len()..count];
        waited.extend(new.iter().map(Instant::elapsed));
    }
    tokio::time::timeout(Duration::from_secs(20), async {
        while !is_drained(&*world.context.log).await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    waited
}

/// As failed logins that all have one distinct id: 120 events a second beside a few others, with
/// the times of a real server.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_of_events_of_one_person_holds_nobody_up() {
    let world = world(|_| {}).await;
    // Twelve seconds, so more than two batches.
    let (parts, each) = (120, 12);
    let mut consumer = Consumer::open(world.context.clone(), Options::default()).await;
    let waited = tokio::select! {
        () = consumer.run() => panic!("the consumer goes on for ever"),
        waited = send_stream(&world, parts, each) => waited,
    };
    let longest = waited.iter().max().unwrap();
    println!("the others waited at most {longest:?}");
    // A batch begins every five seconds.
    assert!(*longest < Duration::from_secs(12), "{waited:?}");
    let rows = stored(&world.context, &world.team).await;
    assert_eq!(rows.len() as u32, parts * each + 1);
    for (n, row) in rows.iter().enumerate().skip(1) {
        let shown: Value = serde_json::from_str(&row.person_properties).unwrap();
        assert_eq!(shown["last"], n, "in their order");
        assert!(shown["text"].is_string());
    }
}

/// The most memory that was needed to work off these events, in megabytes. They are in the log
/// before the consumer starts, as after a restart.
async fn peak_of(world: &World, events: Vec<CapturedEvent>) -> usize {
    append(&*world.context.log, &events).await;
    drop(events);
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
    drain(&world.context, fast()).await;
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with("VmHWM"));
    let kilobytes = line.unwrap().split_whitespace().nth(1).unwrap();
    let peak = kilobytes.parse::<usize>().unwrap() / 1024;
    println!("{peak} MB");
    peak
}

/// A list of small objects as text. As values, the test itself would fill the memory.
fn small_values(bytes: usize) -> String {
    format!("[{}0]", r#"{"":0},"#.repeat(bytes / 7))
}

fn with_text(mut event: CapturedEvent, properties: String) -> CapturedEvent {
    event.properties = serde_json::value::RawValue::from_string(properties).unwrap();
    event
}

/// Ten kilobytes once they are packed. They took 1.1 GB, again after each start, and nobody's
/// events were stored any more.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn small_values_in_the_log_do_not_fill_the_memory() {
    let world = world(|_| {}).await;
    let list = small_values(740_000);
    let events = (0..8).map(|n| {
        let (name, properties) = match n % 4 {
            0 => ("$set", format!(r#"{{"$set":{{"a":{list}}}}}"#)),
            1 => ("$set", format!(r#"{{"$set_once":{{"a":{list}}}}}"#)),
            2 => ("$set", format!(r#"{{"$unset":{list}}}"#)),
            _ => {
                let group = r#""$group_type":"company","$group_key":"a""#;
                let properties = format!(r#"{{{group},"$group_set":{{"a":{list}}}}}"#);
                ("$groupidentify", properties)
            }
        };
        let event = event(&world.team, name, &format!("user-{n}"), n, &json!({}));
        with_text(event, properties)
    });
    let mut events: Vec<_> = events.collect();
    let small = json!({"$set": {"b": 1}});
    events.push(event(&world.team, "$set", "user-0", 8, &small));
    let peak = peak_of(&world, events).await;
    assert!(peak < 500, "{peak} MB");
    assert_eq!(stored(&world.context, &world.team).await.len(), 9);
    let person = world.context.persons.person(world.team.id, "user-0").await;
    let properties = person.unwrap().unwrap().properties;
    assert_eq!(properties["b"], 1);
    assert!(!properties.contains_key("a"), "over the limit of a person");
}

/// Capture takes AI events of up to 12 MB, and one alone would become more than a gigabyte.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn small_values_of_an_ai_event_do_not_fill_the_memory() {
    let world = world(|_| {}).await;
    let list = small_values(11_900_000);
    let ai = |n, properties: String| {
        let event = event(&world.team, "$ai_generation", "user", n, &json!({}));
        with_text(event, format!(r#"{{"$ai_model":"m",{properties}}}"#))
    };
    let events = vec![
        event(&world.team, "$set", "user", 0, &json!({"$set": {"b": 1}})),
        ai(1, format!(r#""$set":{{"a":{list}}}"#)),
        ai(2, format!(r#""$set_once":{{"a":{list}}}"#)),
        ai(3, format!(r#""$unset":{list}"#)),
        event(&world.team, "$set", "user", 4, &json!({"$set": {"c": 1}})),
    ];
    let peak = peak_of(&world, events).await;
    assert!(peak < 600, "{peak} MB");
    let person = world.context.persons.person(world.team.id, "user").await;
    let properties = person.unwrap().unwrap().properties;
    assert_eq!((&properties["b"], &properties["c"]), (&json!(1), &json!(1)));
    assert!(!properties.contains_key("a"));
    // The events are all there, and show the person.
    let rows = stored(&world.context, &world.team).await;
    assert_eq!(rows.len(), 5);
    assert!(rows.iter().all(|row| row.person_properties()["b"] == 1));
}

/// The same with more than a million different names, which are looked up in a map.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_names_of_an_ai_event_do_not_fill_the_memory() {
    // The list is gone before anything is measured.
    let names = {
        let names: Vec<_> = (0..1_250_000).map(|n| format!("\"{n:x}\":0")).collect();
        names.join(",")
    };
    for place in ["$set", "$set_once", "$unset", "$groups", ""] {
        println!("{place}");
        let world = world(|_| {}).await;
        let event = event(&world.team, "$ai_generation", "user", 0, &json!({}));
        let properties = match place {
            "" => format!("{{{names}}}"),
            place => format!(r#"{{"{place}":{{{names}}}}}"#),
        };
        let peak = peak_of(&world, vec![with_text(event, properties)]).await;
        assert!(peak < 450, "{place}: {peak} MB");
        assert_eq!(stored(&world.context, &world.team).await.len(), 1);
    }
}

/// The process ends four times at the same point. Returns how often the batch was then found
/// unfinished.
async fn repeats_at(point: usize) -> u64 {
    let (world, persons) = mixed_world().await;
    for _ in 0..4 {
        drain_until_crash(&world.context, fast(), point).await;
    }
    let file = world.context.config.data_dir.join("ingest/repeats");
    let count = std::fs::read(file).ok().map_or(0, |json| {
        let json: Value = serde_json::from_slice(&json).unwrap();
        json["count"].as_u64().unwrap()
    });
    drain(&world.context, fast()).await;
    check_mixed(&world, &persons).await;
    count
}

/// From the third start on it goes on with less in memory, and all of it comes out the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_batch_with_which_the_process_ends_again_and_again() {
    let points = futures::stream::iter((2..60).step_by(4));
    let counts: Vec<u64> = points.map(repeats_at).buffer_unordered(6).collect().await;
    println!("{counts:?}");
    assert!(counts.iter().any(|count| *count >= 2), "{counts:?}");
}

/// Changes that stay a text until their person is worked on, between others of the same person.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn large_changes_keep_their_order() {
    let list = |n: i64| json!(vec![json!({"n": n}); 200]);
    let one = async |point: Option<usize>| {
        let world = world(|_| {}).await;
        let event = |n, properties: Value| event(&world.team, "$set", "user", n, &properties);
        let events = [
            event(
                0,
                json!({"$set": {"a": 0, "b": 0}, "$set_once": {"first": list(0)}}),
            ),
            event(
                1,
                json!({"$set": {"a": list(1), "b": 1}, "$set_once": {"first": 1}}),
            ),
            event(2, json!({"$set": {"a": 2}, "$unset": ["b"]})),
            event(3, json!({"$set": {"c": list(3)}, "$unset": ["a"]})),
            event(4, json!({"$set": {"b": list(4)}})),
        ];
        append(&*world.context.log, &events).await;
        if let Some(point) = point {
            drain_until_crash(&world.context, fast(), point).await;
        }
        drain(&world.context, fast()).await;
        let person = world.context.persons.person(world.team.id, "user").await;
        // Without those that ingestion adds.
        let own = |mut properties: Value| {
            let fields = properties.as_object_mut().unwrap();
            fields.retain(|key, _| !key.starts_with('$'));
            properties
        };
        let now = own(person.unwrap().unwrap().properties.into());
        let expected = json!({"b": list(4), "c": list(3), "first": list(0)});
        assert_eq!(now, expected);
        let rows = stored(&world.context, &world.team).await;
        let shown: Vec<Value> = rows
            .iter()
            .map(|row| own(row.person_properties()))
            .collect();
        let first = list(0);
        for (row, expected) in shown.iter().zip([
            json!({"a": 0, "b": 0, "first": first}),
            json!({"a": list(1), "b": 1, "first": first}),
            json!({"a": 2, "first": first}),
            json!({"c": list(3), "first": first}),
            json!({"b": list(4), "c": list(3), "first": first}),
        ]) {
            assert_eq!(*row, expected);
        }
        assert_eq!(shown.len(), 5);
    };
    one(None).await;
    let points = futures::stream::iter((2..50).step_by(3));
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
    for run in 1..4 {
        tokio::select! {
            () = drain(&world.context, fast()) => panic!("it is committed"),
            () = async {
                while log.held.load(SeqCst) < run {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            } => {}
        }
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

/// Records can become unreadable between a crash and the repeat. What was decided about
/// the others must still be about them.
#[tokio::test]
async fn records_lost_in_between_move_no_decision() {
    for lost in [vec![1, 2], vec![0], vec![1, 2, 3, 6]] {
        let mut world = world(|_| {}).await;
        let log = NamedLog::default();
        world.context.log = Arc::new(log.clone());
        let mut events: Vec<_> = (0..12)
            .map(|n| event(&world.team, "e", "d", n, &json!({"n": n})))
            .collect();
        // Not stored: sent again.
        events[5] = events[4].clone();
        events[9] = events[8].clone();
        append(&log, &events).await;
        let slow = [Fault::Slow(Duration::from_secs(60))];
        let faults = Faults::start(&world.context.config.clickhouse.url, slow).await;
        let context = with_clickhouse(&world.context, &faults.url);
        tokio::select! {
            () = drain(&context, fast()) => panic!("it is not held up"),
            () = async {
                while faults.left() > 0 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            } => {}
        }
        for offset in &lost {
            log.log.lose(Stream::Events, *offset);
        }
        drain(&world.context, fast()).await;
        let rows = stored(&world.context, &world.team).await;
        let found: Vec<_> = rows
            .iter()
            .map(|row| row.properties()["n"].clone())
            .collect();
        let expected: Vec<_> = (0..12)
            .filter(|n| ![5, 9].contains(n) && !lost.contains(n))
            .map(Value::from)
            .collect();
        assert_eq!(found, expected, "without {lost:?}");
    }
}

#[tokio::test]
async fn a_team_with_events_is_marked() {
    let world = world(|_| {}).await;
    append(
        &*world.context.log,
        &[event(&world.team, "e", "d", 0, &json!({}))],
    )
    .await;
    drain(&world.context, fast()).await;
    for (team, expected) in [(&world.team, true), (&world.other, false)] {
        let marked: bool = sqlx::query_scalar("SELECT ingested_event FROM teams WHERE id = $1")
            .bind(team.id)
            .fetch_one(&world.context.postgres)
            .await
            .unwrap();
        assert_eq!(marked, expected);
    }
}

/// Somebody new logs in, and the id from before belongs to another known user.
#[tokio::test]
async fn a_refused_merge_leaves_the_new_id_a_person_of_its_own() {
    let world = world(|_| {}).await;
    let login = |id: &str, n| {
        let source = if n == 0 { "browser" } else { "first" };
        event(
            &world.team,
            "$identify",
            id,
            n,
            &json!({"$anon_distinct_id": source}),
        )
    };
    append(
        &*world.context.log,
        &[login("first", 0), login("second", 1)],
    )
    .await;
    drain(&world.context, fast()).await;
    let rows = stored(&world.context, &world.team).await;
    assert_ne!(rows[0].person_id, rows[1].person_id);
    assert_eq!(rows[1].person_mode, "full");
    let warnings = warnings(&world.context, &world.team).await;
    assert_eq!(
        warnings,
        [("cannot_merge_already_identified".to_owned(), 1)]
    );
}

/// PostHog looks the person up and leaves it alone.
#[tokio::test]
async fn exceptions_only_read_the_person() {
    let world = world(|_| {}).await;
    let context = &world.context;
    let team = &world.team;
    let shown = json!({"$browser": "Firefox", "$set": {"a": 2}, "$set_once": {"b": 2},
        "$groups": {"company": "acme"}});
    append(
        &*context.log,
        &[
            event(team, "$exception", "nobody", 0, &shown),
            event(team, "e", "known", 1, &json!({"$set": {"a": 1}})),
            event(team, "$exception", "known", 2, &shown),
        ],
    )
    .await;
    drain(context, fast()).await;
    let rows = stored(context, team).await;
    assert!(
        context
            .persons
            .person(team.id, "nobody")
            .await
            .unwrap()
            .is_none()
    );
    let person = context.persons.person(team.id, "known").await.unwrap();
    assert_eq!(person.unwrap().properties["a"], 1);
    let of = |row: &Stored| serde_json::from_str::<Value>(&row.person_properties).unwrap();
    assert_eq!(of(&rows[0]), json!({}));
    assert_eq!(of(&rows[2])["a"], 1);
    assert_eq!(of(&rows[2]).get("$browser"), None);
    assert_eq!(rows[1].person_id, rows[2].person_id);
    let properties = rows[2].properties();
    assert_eq!(properties["$browser"], "Firefox");
    assert!(properties.get("$set").is_none() && properties.get("$set_once").is_none());
    let types = context.persons.group_types(team.project_id).await.unwrap();
    assert!(types.is_empty(), "{types:?}");
    assert!(rows.iter().all(|row| row.person_mode == "full"));
}

/// They are for the filters, and tell queries that this one is true or false.
#[tokio::test]
async fn properties_of_grouped_exceptions_are_known() {
    let world = world(|_| {}).await;
    let (context, team) = (&world.context, &world.team);
    let list = json!({"$exception_list": [{"type": "E", "value": "v"}]});
    append(&*context.log, &[event(team, "$exception", "d", 0, &list)]).await;
    drain(context, fast()).await;
    let found: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT name, property_type FROM property_definitions \
         WHERE project_id = $1 AND name IN ('$exception_handled', '$exception_types') ORDER BY name",
    )
    .bind(team.project_id)
    .fetch_all(&context.postgres)
    .await
    .unwrap();
    let boolean = Some("Boolean".to_owned());
    let wanted = [
        ("$exception_handled".to_owned(), boolean),
        ("$exception_types".to_owned(), None),
    ];
    assert_eq!(found, wanted);
}

/// The version before can read nothing that this one writes. It must not throw it away.
#[tokio::test]
async fn records_of_a_newer_version_wait() {
    let world = world(|_| {}).await;
    let log = &world.context.log;
    append(&**log, &[event(&world.team, "before", "d", 0, &json!({}))]).await;
    log.append(Stream::Events, vec!["\x09new".into()])
        .await
        .unwrap();
    append(&**log, &[event(&world.team, "after", "d", 1, &json!({}))]).await;
    tokio::select! {
        () = drain(&world.context, fast()) => panic!("it goes on"),
        reason = support::stopped(&**log, "ingest") => assert!(reason.contains("newer version")),
    }
    let position = log.position(Stream::Events, app_core::log::Consumer::Ingest);
    assert_eq!(position.await.unwrap().committed, 1);
    let rows = stored(&world.context, &world.team).await;
    assert_eq!(rows.len(), 1);
}

#[tokio::test]
async fn a_type_without_an_index_is_asked_once_per_batch() {
    let mut world = world(|_| {}).await;
    let persons = FlakyPersons::new(world.context.persons.clone());
    persons.no_room.store(true, SeqCst);
    world.context.persons = persons.clone();
    let send = async |from: u32| {
        let events: Vec<_> = (from..from + 20)
            .map(|n| {
                event(
                    &world.team,
                    "e",
                    "d",
                    n,
                    &json!({"$groups": {"sixth": "a"}}),
                )
            })
            .collect();
        append(&*world.context.log, &events).await;
    };
    send(0).await;
    let mut consumer = app_ingest::Consumer::open(world.context.clone(), fast()).await;
    consumer.step().await;
    assert_eq!(persons.calls("group_index"), 1);
    // There can be room later.
    persons.no_room.store(false, SeqCst);
    send(100).await;
    consumer.step().await;
    let rows = stored(&world.context, &world.team).await;
    let groups: Vec<_> = rows.iter().map(|row| row.group_0.as_str()).collect();
    assert_eq!(groups[..20], [""; 20]);
    assert_eq!(groups[20..], ["a"; 20]);
}

/// A team that wants no persons gets none, also for ids that are known.
#[tokio::test]
async fn nobody_is_upgraded_against_the_setting() {
    for (opt_out, expected) in [(false, "force_upgrade"), (true, "propertyless")] {
        let mut world = world(|team| team.person_processing_opt_out = opt_out).await;
        let persons = FlakyPersons::new(world.context.persons.clone());
        persons.upgrades.store(true, SeqCst);
        world.context.persons = persons;
        let without = json!({"$process_person_profile": false});
        append(
            &*world.context.log,
            &[event(&world.team, "e", "d", 0, &without)],
        )
        .await;
        drain(&world.context, fast()).await;
        let rows = stored(&world.context, &world.team).await;
        assert_eq!(rows[0].person_mode, expected);
    }
}

#[tokio::test]
async fn a_batch_of_unreadable_records_is_reported_today() {
    let world = world(|_| {}).await;
    let old = async || {
        sqlx::query_scalar::<_, i64>(
            "SELECT coalesce(sum(count), 0)::bigint FROM ingestion_warnings \
             WHERE type = 'unreadable_record' AND day < now() - interval '2 days'",
        )
        .fetch_one(&world.context.postgres)
        .await
        .unwrap()
    };
    let before = old().await;
    let log = &world.context.log;
    log.append(Stream::Events, vec!["\x01{\"secret".into()])
        .await
        .unwrap();
    drain(&world.context, fast()).await;
    assert_eq!(old().await, before);
    let directory = world.directory.path().join("ingest/unreadable");
    let file = std::fs::read_dir(directory)
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let mode = std::os::unix::fs::PermissionsExt::mode(&file.metadata().unwrap().permissions());
    assert_eq!(mode & 0o777, 0o600, "it can hold personal data");
}

#[tokio::test]
async fn cookieless_sessions_end_after_half_an_hour() {
    let world = world(|team| team.cookieless_enabled = true).await;
    let visit = json!({"$cookieless_mode": true, "$raw_user_agent": "a", "$host": "h.example"});
    let events: Vec<_> = [0, 29, 58, 89]
        .map(|minute| event(&world.team, "e", "$posthog_cookieless", minute * 60, &visit))
        .into();
    append(&*world.context.log, &events).await;
    drain(&world.context, fast()).await;
    let rows = stored(&world.context, &world.team).await;
    let sessions: Vec<_> = rows.iter().map(|row| &row.session_id).collect();
    assert_eq!(sessions[0], sessions[1]);
    assert_eq!(sessions[1], sessions[2]);
    assert_ne!(sessions[2], sessions[3]);
    assert!(
        rows.iter()
            .all(|row| row.distinct_id == rows[0].distinct_id)
    );
}

/// The process dies just after each of the inserts of a batch, before it knows that it
/// worked. Then the limit is another one, as if the rows had changed their size.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_insert_that_was_sent_never_changes() {
    let cases = (0..7).flat_map(|passed| [200_000, 1_000_000].map(|limit| (passed, limit)));
    let one = async |(passed, limit): (usize, usize)| {
        let world = world(|_| {}).await;
        let large = json!({"$set": {"large": "x".repeat(50_000)}});
        // Seven inserts. The last one has enough rows to be split as well.
        let mut events = vec![event(&world.team, "e", "user", 0, &large)];
        events.extend((1..66).map(|n| event(&world.team, "e", "user", n, &json!({}))));
        append(&*world.context.log, &events).await;
        let mut faults = vec![Fault::None; passed];
        faults.extend([Fault::NoAnswer, Fault::Slow(Duration::from_secs(60))]);
        let proxy = Faults::start(&world.context.config.clickhouse.url, faults).await;
        let options = Options {
            insert_bytes: 500_000,
            ..fast()
        };
        let context = with_clickhouse(&world.context, &proxy.url);
        tokio::select! {
            () = drain(&context, options.clone()) => panic!("only {passed} inserts"),
            () = async {
                while proxy.left() > 0 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            } => {}
        }
        let options = Options {
            insert_bytes: limit,
            ..options
        };
        drain(&world.context, options).await;
        let rows = stored(&world.context, &world.team).await.len();
        assert_eq!(rows, 66, "after {passed} inserts, then {limit}");
    };
    futures::stream::iter(cases)
        .for_each_concurrent(4, one)
        .await;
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
    let mut consumer = app_ingest::Consumer::open(context.clone(), small()).await;
    std::fs::write(directory.join("started"), "").unwrap();
    while !is_drained(&*context.log).await {
        consumer.step().await;
    }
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
        let started = directory.join("started");
        let (mut kills, mut in_a_batch) = (0, 0);
        loop {
            let _ = std::fs::remove_file(&started);
            let mut child = start();
            let wait = async |until: &dyn Fn() -> bool, child: &mut std::process::Child| {
                let mut status = child.try_wait().unwrap();
                while status.is_none() && !until() {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    status = child.try_wait().unwrap();
                }
                status
            };
            // A few die while they start, the others while they work. The last one may
            // finish, so that the test ends.
            let mut status = None;
            if kills % 8 != 7 {
                status = wait(&|| started.exists(), &mut child).await;
            }
            let time = if kills < 40 {
                Duration::from_micros(rand::random_range(0..120_000))
            } else {
                Duration::from_secs(60)
            };
            let end = tokio::time::Instant::now() + time;
            if status.is_none() {
                status = wait(&|| tokio::time::Instant::now() >= end, &mut child).await;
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
            let (log, _) = DiskLog::open(&directory.join("log"));
            let position = OpenLog(log, String::new());
            let ingest = app_core::log::Consumer::Ingest;
            let position = position.position(Stream::Events, ingest).await;
            in_a_batch += usize::from(position.is_ok_and(|p| p.prepared.is_some()));
        }
        println!("killed {kills} times, {in_a_batch} of them in a batch");
        assert!(in_a_batch >= 3);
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
        .append(Stream::Events, vec!["\x01{new".into()])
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
    assert_eq!(std::fs::read(&files[0]).unwrap(), b"\x01{new");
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
    let mut reader = world.context.live.subscribe(world.team.id);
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

/// When all teams shared one channel, the burst pushed the event out before a page could
/// read it, and its live view stayed empty.
#[tokio::test]
async fn a_burst_of_another_team_leaves_the_live_view_alone() {
    let world = world(|_| {}).await;
    let mut reader = world.context.live.subscribe(world.team.id);
    let mut events = vec![event(&world.team, "watched", "d", 0, &json!({}))];
    events.extend((1..=600).map(|n| event(&world.other, "burst", "d", n, &json!({}))));
    append(&*world.context.log, &events).await;
    drain(&world.context, fast()).await;
    let live = reader.recv().await.expect("the event was pushed out");
    assert_eq!((live.team_id, &*live.event), (world.team.id, "watched"));
    assert!(reader.is_empty());
}

/// A page that reads nothing, with more events than there is room for.
#[tokio::test]
async fn a_slow_viewer_does_not_slow_the_events_down() {
    let world = world(|_| {}).await;
    let large = json!({"text": "x".repeat(100_000)});
    let mut times = vec![];
    let mut viewer = None;
    for (team, is_watched) in [(&world.other, false), (&world.team, true)] {
        if is_watched {
            viewer = Some(world.context.live.subscribe(team.id));
        }
        let events: Vec<_> = (0..200).map(|n| event(team, "e", "d", n, &large)).collect();
        append(&*world.context.log, &events).await;
        let start = std::time::Instant::now();
        drain(&world.context, fast()).await;
        times.push(start.elapsed());
        assert_eq!(stored(&world.context, team).await.len(), 200);
    }
    println!("without a viewer, and with a slow viewer: {times:?}");
    assert!(
        times[1] < times[0] * 3 + std::time::Duration::from_secs(1),
        "{times:?}"
    );
    let waiting = viewer.unwrap().len();
    assert!((1..200).contains(&waiting), "{waiting} events wait");
}

/// The install page of a new project waits for this.
#[tokio::test]
async fn a_team_knows_that_events_arrive() {
    let world = world(|_| {}).await;
    let has_events = async || -> bool {
        sqlx::query_scalar("SELECT ingested_event FROM teams WHERE id = $1")
            .bind(world.team.id)
            .fetch_one(&world.context.postgres)
            .await
            .unwrap()
    };
    assert!(!has_events().await);
    append(
        &*world.context.log,
        &[event(&world.team, "e", "d", 0, &json!({}))],
    )
    .await;
    drain(&world.context, fast()).await;
    assert!(has_events().await);
}

/// The first answer got lost, and the corrected time of the repeat is after midnight.
#[tokio::test]
async fn a_repeat_across_midnight_is_one_event() {
    let world = world(|_| {}).await;
    let mut first = event(&world.team, "e", "d", 0, &json!({}));
    first.timestamp = "2025-06-15T23:59:59.5Z".parse().unwrap();
    let mut again = first.clone();
    again.timestamp += chrono::Duration::milliseconds(1100);
    // The same uuid at another time of the next day is another event, as in PostHog.
    let mut other = first.clone();
    other.timestamp += chrono::Duration::hours(12);
    append(&*world.context.log, &[first.clone()]).await;
    drain(&world.context, fast()).await;
    // Another run, so the window comes from the table.
    append(&*world.context.log, &[again, other]).await;
    drain(&world.context, fast()).await;
    let rows = stored(&world.context, &world.team).await;
    assert_eq!(rows.len(), 2);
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

/// Whatever is wrong with the table of sessions, events are stored, and the sessions that
/// it misses are marked, also those of long ago.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sessions_that_cannot_be_written_are_marked() {
    let world = world(|_| {}).await;
    let database = format!("ingest_{}", uuid::Uuid::new_v4().simple());
    let home = &world.context.clickhouse;
    let create = home.statement(format!("CREATE DATABASE {database}"));
    create.execute().await.unwrap();
    let mut config = world.context.config.clickhouse.clone();
    config.database = database.clone();
    let clickhouse = app_core::clickhouse::ClickHouse::new(config).unwrap();
    let migrated = app_core::schema::migrate_clickhouse(&world.context.postgres, &clickhouse);
    migrated.await.unwrap();
    let mut context = world.context.clone();
    context.clickhouse = clickhouse.clone();
    context.clickhouse_read = clickhouse.clone();
    let run = async |sql: &str| {
        let answer = clickhouse.statement(sql).execute().await.unwrap();
        String::from_utf8_lossy(&answer).trim().to_owned()
    };
    let old = |n: u32, session: &str| {
        let mut event = event(
            &world.team,
            "$pageview",
            "p",
            n,
            &json!({"$session_id": session}),
        );
        event.timestamp -= chrono::Duration::days(10 * i64::from(n));
        event
    };
    let marks = "SELECT count() FROM sessions_changed";

    let events = [old(0, "a"), old(1, "b"), old(4, "c"), old(5, "")];
    append(&*context.log, &events[..1]).await;
    drain(&context, fast()).await;
    assert_eq!(run(marks).await, "0");
    assert_eq!(run("SELECT count() FROM sessions").await, "1");

    run("RENAME TABLE sessions TO away").await;
    append(&*context.log, &events[1..]).await;
    drain(&context, fast()).await;
    assert_eq!(stored(&context, &world.team).await.len(), 4);
    let same = "SELECT
        (SELECT arraySort(groupUniqArray((day, team_id, session_key))) FROM sessions_changed) =
        (SELECT arraySort(groupUniqArray((toDate(timestamp), team_id, cityHash64(session_id))))
             FROM events WHERE session_id IN ('b', 'c')) AND
        (SELECT uniqExact(session_key) FROM sessions_changed) = 2";
    assert_eq!(run(same).await, "1");
    let without = async || {
        let metrics = app_ingest::metrics(&*context.log).await;
        metrics.inserts_without_sessions
    };
    assert!(without().await > 0);

    // And when it is there again, the next ones are written at once.
    run("RENAME TABLE away TO sessions").await;
    run("TRUNCATE TABLE sessions_changed").await;
    append(&*context.log, &[old(6, "d")]).await;
    drain(&context, fast()).await;
    assert_eq!(run(marks).await, "0");
    assert_eq!(run("SELECT count() FROM sessions").await, "2");
    assert_eq!(without().await, 0);
    let drop = home.statement(format!("DROP DATABASE {database} SYNC"));
    drop.execute().await.unwrap();
}

/// ClickHouse was killed after it wrote the token of a batch, and before its rows were in
/// place. Here the rows are deleted, which leaves the token too.
#[tokio::test]
async fn rows_that_clickhouse_only_believes_to_have_are_stored_again() {
    for kept in ["false", "event = 'kept'", "distinct_id != 'lost'"] {
        let mut world = world(|_| {}).await;
        let log = NamedLog::default();
        world.context.log = Arc::new(log.clone());
        let mut events: Vec<_> = (0..60)
            .map(|n| {
                let name = ["kept", "e", "$pageview"][n as usize % 3];
                let distinct_id = ["lost", "é'\\"][n as usize % 2];
                event(
                    &world.team,
                    name,
                    distinct_id,
                    n,
                    &json!({"n": n, "$session_id": "s"}),
                )
            })
            .collect();
        // Of more than one month, so of more than one part, and one from before 1970.
        for (n, days) in [(10, 40), (11, 80), (13, 25_000)] {
            events[n].timestamp -= chrono::Duration::days(days);
        }
        append(&log, &events).await;
        log.holds_commits.store(true, SeqCst);
        tokio::select! {
            () = drain(&world.context, fast()) => panic!("it is committed"),
            () = async {
                while log.held.load(SeqCst) == 0 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            } => {}
        }
        let before = stored(&world.context, &world.team).await;
        assert_eq!(before.len(), 60);
        let delete = format!("DELETE FROM events WHERE team_id = {{team:Int64}} AND NOT ({kept})");
        // A merge at the same time can bring some of them back.
        let left = loop {
            let delete = world.context.clickhouse.statement(&delete);
            delete.param("team", world.team.id).execute().await.unwrap();
            let left = stored(&world.context, &world.team).await.len();
            if left <= 30 {
                break left;
            }
        };
        assert_eq!(left == 0, kept == "false");
        log.holds_commits.store(false, SeqCst);
        drain(&world.context, fast()).await;
        assert_eq!(stored(&world.context, &world.team).await, before, "{kept}");
    }
}
