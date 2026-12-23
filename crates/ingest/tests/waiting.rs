//! Exceptions wait on disk for their source maps, and nothing else does.
#![allow(clippy::unwrap_used)]

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::Duration;

use app_core::context::Context;
use app_core::event::CapturedEvent;
use app_core::teams::Team;
use app_core::testing::MemoryBlobs;
use app_ingest::{Consumer, Options};
use chrono::Utc;
use serde_json::json;
use support::{World, append, drain, drain_until_crash, event, fast, is_drained, stored, world};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

/// A server of scripts that answers only while it is open. The scripts name no source map,
/// which is found out by loading them, and there is none beside them.
struct Scripts {
    address: String,
    is_open: Arc<AtomicBool>,
}

impl Scripts {
    async fn start(is_open: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let is_open = Arc::new(AtomicBool::new(is_open));
        let open = is_open.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let open = open.clone();
                tokio::spawn(async move {
                    let mut request = [0; 4096];
                    let length = stream.read(&mut request).await.unwrap_or_default();
                    let request = String::from_utf8_lossy(&request[..length]);
                    let is_map = request
                        .lines()
                        .next()
                        .is_some_and(|line| line.contains(".map"));
                    while !open.load(SeqCst) {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                    let answer = match is_map {
                        true => {
                            "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                        }
                        false => {
                            "HTTP/1.1 200 OK\r\ncontent-length: 3\r\nconnection: close\r\n\r\na()"
                        }
                    };
                    let _ = stream.write_all(answer.as_bytes()).await;
                });
            }
        });
        Self { address, is_open }
    }

    /// An exception that arrives now.
    fn exception(&self, team: &Team, n: u32) -> CapturedEvent {
        let url = format!("http://{}/{n}.js", self.address);
        let frame = json!({"platform": "web:javascript", "filename": url, "function": "t",
            "lineno": 1, "colno": 5});
        let mut event = event(
            team,
            "$exception",
            "d",
            n,
            &json!({"$exception_list": [
            {"type": "E", "value": "v", "stacktrace": {"type": "raw", "frames": [frame]}}]}),
        );
        event.received_at = Utc::now();
        event
    }
}

async fn open_world() -> World {
    let mut world = world(|_| {}).await;
    world.context.blobs = Arc::new(MemoryBlobs::default());
    let mut config = (*world.context.config).clone();
    config.allow_private_network = true;
    world.context.config = Arc::new(config);
    world
}

fn files(context: &Context) -> usize {
    let directory = context.config.data_dir.join("ingest/waiting");
    std::fs::read_dir(directory).into_iter().flatten().count()
}

async fn settle(consumer: &mut Consumer, context: &Context) {
    let work = async {
        while !is_drained(&*context.log).await || files(context) > 0 {
            consumer.step().await;
        }
    };
    let done = tokio::time::timeout(Duration::from_secs(60), work).await;
    done.expect("exceptions wait for ever");
}

/// What the frame of the only exception says about its source map.
async fn failure(context: &Context, team: &Team) -> String {
    let rows = stored(context, team).await;
    let mut all = rows.iter().filter(|row| row.event == "$exception");
    let one = all.next().expect("the exception is stored").properties();
    assert!(all.next().is_none(), "it is stored once");
    assert!(one["$exception_issue_id"].is_string(), "{one}");
    let frame = &one["$exception_list"][0]["stacktrace"]["frames"][0];
    frame["resolve_failure"].as_str().unwrap().to_owned()
}

async fn issues(context: &Context, team: &Team) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM error_issues WHERE team_id = $1")
        .bind(team.id)
        .fetch_one(&context.postgres)
        .await
        .unwrap()
}

#[tokio::test]
async fn nothing_else_waits() {
    let world = open_world().await;
    let (context, team, other) = (&world.context, &world.team, &world.other);
    let scripts = Scripts::start(false).await;
    let events = [
        scripts.exception(team, 0),
        event(team, "e", "d", 1, &json!({})),
        event(other, "e", "d", 2, &json!({})),
        event(
            other,
            "$exception",
            "d",
            3,
            &json!({"$exception_list": [{"type": "E"}]}),
        ),
    ];
    append(&*context.log, &events).await;
    let start = std::time::Instant::now();
    drain(context, fast()).await;
    // More of the same project while it waits, and after a restart.
    append(&*context.log, &[event(team, "e", "d", 4, &json!({}))]).await;
    drain(context, fast()).await;
    assert!(
        start.elapsed() < Duration::from_secs(4),
        "{:?}",
        start.elapsed()
    );
    let names =
        |rows: Vec<support::Stored>| rows.into_iter().map(|row| row.event).collect::<Vec<_>>();
    assert_eq!(names(stored(context, team).await), ["e", "e"]);
    assert_eq!(names(stored(context, other).await), ["e", "$exception"]);
    assert_eq!((files(context), issues(context, team).await), (1, 0));
    let metrics = app_ingest::metrics(&*context.log).await;
    assert_eq!((metrics.exceptions_waiting, metrics.events_parked), (1, 0));
    assert!(metrics.exceptions_waiting_seconds < 60);

    scripts.is_open.store(true, SeqCst);
    let mut consumer = Consumer::open(context.clone(), fast()).await;
    settle(&mut consumer, context).await;
    assert!(failure(context, team).await.contains("names no source map"));
    assert_eq!(issues(context, team).await, 1);
    // One that comes again is still a duplicate.
    append(&*context.log, &events[..1]).await;
    settle(&mut consumer, context).await;
    assert!(failure(context, team).await.contains("names no source map"));
    let metrics = app_ingest::metrics(&*context.log).await;
    assert_eq!(
        (
            metrics.exceptions_waiting,
            metrics.exceptions_waiting_seconds
        ),
        (0, 0)
    );
}

#[tokio::test]
async fn a_map_that_never_comes() {
    let world = open_world().await;
    let (context, team) = (&world.context, &world.team);
    let scripts = Scripts::start(false).await;
    append(&*context.log, &[scripts.exception(team, 0)]).await;
    let options = Options {
        maps_patience: Duration::from_secs(2),
        ..fast()
    };
    let mut consumer = Consumer::open(context.clone(), options).await;
    settle(&mut consumer, context).await;
    assert!(
        failure(context, team)
            .await
            .contains("did not arrive in time")
    );
    // The ingestion stood still for an hour: these begin to wait now.
    let mut old = scripts.exception(&world.other, 1);
    old.received_at -= chrono::Duration::hours(1);
    append(&*context.log, &[old]).await;
    consumer.step().await;
    assert_eq!(files(context), 1);
    scripts.is_open.store(true, SeqCst);
    settle(&mut consumer, context).await;
    let failure = failure(context, &world.other).await;
    assert!(!failure.contains("did not arrive in time"), "{failure}");
}

/// Nobody else waits when there is no room for more that waits.
#[tokio::test]
async fn no_room_for_more() {
    let mut world = open_world().await;
    let mut config = (*world.context.config).clone();
    // A quarter of a twentieth is for one project.
    config.log_max_bytes = 80;
    world.context.config = Arc::new(config);
    let (context, team) = (&world.context, &world.team);
    let scripts = Scripts::start(false).await;
    let mut consumer = Consumer::open(context.clone(), fast()).await;
    append(&*context.log, &[scripts.exception(team, 0)]).await;
    consumer.step().await;
    assert_eq!(files(context), 1);
    append(&*context.log, &[scripts.exception(team, 1)]).await;
    while !is_drained(&*context.log).await {
        consumer.step().await;
    }
    assert_eq!(files(context), 1);
    assert!(
        failure(context, team)
            .await
            .contains("did not arrive in time")
    );
}

/// One project with many scripts that do not answer, and one with a script that does.
#[tokio::test]
async fn projects_do_not_wait_for_each_other() {
    let world = open_world().await;
    let (context, team, hostile) = (&world.context, &world.team, &world.other);
    let (slow, quick) = (Scripts::start(false).await, Scripts::start(true).await);
    let mut events: Vec<_> = (0..200).map(|n| slow.exception(hostile, n)).collect();
    events.push(quick.exception(team, 200));
    append(&*context.log, &events).await;
    let mut consumer = Consumer::open(context.clone(), fast()).await;
    let start = std::time::Instant::now();
    while stored(context, team).await.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(5));
        consumer.step().await;
    }
    assert!(failure(context, team).await.contains("names no source map"));
    assert!(stored(context, hostile).await.is_empty());
}

/// The process ends at any point: before the exceptions are set aside, while they are, and
/// when they are worked off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn each_is_stored_once_whatever_happens() {
    let mut crashes = 0;
    let first = rand::random_range(1..3);
    for point in (first..80).step_by(2) {
        let world = open_world().await;
        let (context, team) = (&world.context, &world.team);
        let scripts = Scripts::start(false).await;
        let events: Vec<_> = (0..6)
            .map(|n| match n % 2 {
                0 => scripts.exception(team, n),
                _ => event(team, "e", "d", n, &json!({})),
            })
            .collect();
        append(&*context.log, &events).await;
        let options = || Options {
            batch_events: 4,
            ..fast()
        };
        crashes += usize::from(!drain_until_crash(context, options(), point).await);
        scripts.is_open.store(point % 4 < 2, SeqCst);
        // Something in the log, so that it does not end at once.
        append(&*context.log, &[event(team, "e", "d", 7, &json!({}))]).await;
        crashes += usize::from(!drain_until_crash(context, options(), point).await);
        scripts.is_open.store(true, SeqCst);
        let mut consumer = Consumer::open(context.clone(), options()).await;
        settle(&mut consumer, context).await;
        let mut uuids: Vec<_> = stored(context, team)
            .await
            .iter()
            .map(|row| row.uuid)
            .collect();
        uuids.sort();
        let mut all: Vec<_> = events.iter().map(|event| event.uuid).collect();
        all.push(event(team, "e", "d", 7, &json!({})).uuid);
        assert_eq!(uuids, all, "point {point}");
        // One for each script.
        assert_eq!(issues(context, team).await, 3, "point {point}");
    }
    assert!(crashes > 10, "{crashes}");
}

/// Whatever the rhythm in which the exceptions of many projects are looked at.
#[tokio::test]
async fn many_projects_that_wait_do_not_stop_the_log() {
    let mut world = open_world().await;
    let hostile = support::add_teams(&mut world, 10).await;
    let (context, team) = (&world.context, &world.team);
    let scripts = Scripts::start(false).await;
    let mut consumer = Consumer::open(context.clone(), fast()).await;
    // Each begins to wait at another time of the half second between two looks.
    let sending = async {
        for (n, hostile) in (0..).zip(&hostile) {
            append(&*context.log, &[scripts.exception(hostile, n)]).await;
            tokio::time::sleep(Duration::from_millis(45)).await;
        }
        while files(context) < hostile.len() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::select! {
        () = consumer.run() => {}
        () = sending => {}
    }

    // Longer than from one of these times to the next.
    consumer.options.gather = Duration::from_millis(200);
    append(&*context.log, &[event(team, "e", "d", 50, &json!({}))]).await;
    let start = std::time::Instant::now();
    let watching = async {
        while stored(context, team).await.is_empty() {
            assert!(start.elapsed() < Duration::from_secs(5), "it never comes");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::select! {
        () = consumer.run() => {}
        () = watching => {}
    }
    assert_eq!(files(context), 10);
}
