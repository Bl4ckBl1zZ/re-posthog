//! The mirror against a pretended old PostHog.
#![allow(clippy::unwrap_used)]

mod support;

use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::config::Mirror;
use app_core::context::Context;
use app_core::event::{CapturedReplay, LogRecord};
use app_core::log::{Consumer, DurableLog, LogError, Start, Stream};
use app_core::testing::MemoryLog;
use app_ingest::{MirrorOptions, run_mirror};
use serde_json::{Value, json};
use support::{World, append, drain, event, fast, world};
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn options() -> MirrorOptions {
    MirrorOptions {
        gather: Duration::ZERO,
        retry: Duration::from_millis(60),
        timeout: Duration::from_millis(500),
        check: Duration::from_millis(100),
        ..MirrorOptions::default()
    }
}

async fn mirrored(url: &str) -> (World, MemoryLog) {
    let mut world = world(|_| {}).await;
    let mut config = (*world.context.config).clone();
    config.mirror = Some(Mirror {
        url: url.into(),
        marker: "m-1".into(),
    });
    world.context.config = Arc::new(config);
    let log = MemoryLog::default();
    world.context.log = Arc::new(log.clone());
    (world, log)
}

fn body(request: &Request) -> Value {
    assert_eq!(request.headers["content-encoding"], "gzip");
    assert_eq!(request.headers["x-mirrored-by"], "m-1");
    assert_eq!(request.url.query(), None);
    let mut text = String::new();
    flate2::read::GzDecoder::new(&*request.body)
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The numbers `n` of the events, in the order in which they were taken.
async fn taken(server: &MockServer) -> Vec<u64> {
    let requests = server.received_requests().await.unwrap();
    let requests = requests
        .iter()
        .filter(|request| request.url.path() == "/batch/");
    let events = requests.flat_map(|request| body(request)["batch"].as_array().unwrap().clone());
    events
        .map(|event| event["properties"]["n"].as_u64().unwrap())
        .collect()
}

async fn recordings(server: &MockServer) -> Vec<String> {
    let requests = server.received_requests().await.unwrap();
    let requests = requests
        .iter()
        .filter(|request| request.url.path() == "/s/");
    let id = |request: &Request| {
        body(request)[0]["properties"]["$window_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    requests.map(id).collect()
}

/// Runs the mirror until everything is sent.
async fn forward(context: &Context, stream: Stream) {
    let done = async {
        loop {
            let end = context.log.bounds(stream).await.unwrap().end;
            let position = context.log.position(stream, Consumer::Mirror).await;
            if position.is_ok_and(|p| p.committed == end) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::select! {
        () = run_mirror(context.clone(), options()) => unreachable!(),
        done = tokio::time::timeout(Duration::from_secs(20), done) => done.expect("not finished"),
    }
}

async fn forward_for(context: &Context, time: Duration) {
    let run = run_mirror(context.clone(), options());
    assert!(tokio::time::timeout(time, run).await.is_err());
}

async fn answers(server: &MockServer, status: u16, times: u64) {
    let mock = Mock::given(method("POST")).respond_with(ResponseTemplate::new(status));
    mock.up_to_n_times(times).mount(server).await;
}

async fn accepts(server: &MockServer) {
    let answer = ResponseTemplate::new(200).set_body_json(json!({"status": "Ok"}));
    Mock::given(method("POST"))
        .respond_with(answer)
        .mount(server)
        .await;
}

fn numbered(world: &World, range: std::ops::Range<u32>) -> Vec<app_core::event::CapturedEvent> {
    let events = range.map(|n| {
        event(
            &world.team,
            "e",
            &format!("p{}", n % 3),
            n,
            &json!({"n": n}),
        )
    });
    events.collect()
}

fn recording(world: &World, session: &str, window: &str) -> bytes::Bytes {
    let replay = CapturedReplay {
        token: world.team.api_token.clone(),
        uuid: Uuid::new_v4(),
        distinct_id: "d".into(),
        session_id: session.into(),
        window_id: window.into(),
        received_at: chrono::Utc::now(),
        sent_at: Some(chrono::Utc::now()),
        snapshot_source: "web".into(),
        library: "web".into(),
        host: None,
        items: serde_json::value::RawValue::from_string(
            r#"[{"type":3,"data":"\u0000\u008b","timestamp":1750000000000}]"#.into(),
        )
        .unwrap(),
    };
    replay.encode().unwrap()
}

#[tokio::test]
async fn events_arrive_in_order_with_what_the_old_side_needs() {
    let server = MockServer::start().await;
    accepts(&server).await;
    let (world, log) = mirrored(&server.uri()).await;
    let mut events = numbered(&world, 0..50);
    events[7].sent_at = Some(events[7].received_at);
    append(&log, &events).await;
    let mut other = event(&world.other, "other", "x", 90, &json!({"n": 90}));
    other.ip = None;
    append(&log, &[other]).await;
    // Our own event, which came back.
    append(
        &log,
        &[event(
            &world.team,
            "e",
            "x",
            91,
            &json!({"n": 91, "$mirrored_by": "m-1"}),
        )],
    )
    .await;
    forward(&world.context, Stream::Events).await;
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2, "one for each project");
    for request in &requests {
        let body = body(request);
        assert_eq!(
            body.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["api_key", "batch"]
        );
        let batch = body["batch"].as_array().unwrap();
        if body["api_key"] == world.other.api_token.as_str() {
            assert_eq!(batch[0]["properties"]["$ip"], "0.0.0.0");
            assert_eq!(batch[0]["properties"]["$geoip_disable"], true);
            continue;
        }
        let order: Vec<_> = batch
            .iter()
            .map(|e| e["properties"]["n"].as_u64().unwrap())
            .collect();
        assert_eq!(order, (0..50).collect::<Vec<_>>());
        assert_eq!(batch[7]["uuid"], events[7].uuid.to_string());
        assert!(batch.iter().all(|e| e.get("sent_at").is_none()));
        assert!(batch[7]["properties"]["$sent_at"].is_string());
        assert_eq!(batch[7]["properties"]["$mirrored_by"], "m-1");
        assert_eq!(batch[7]["properties"]["$ip"], "203.0.113.7");
    }
}

#[tokio::test]
async fn an_old_instance_that_is_away_gets_everything_later() {
    // An address where nobody answers yet.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let (world, log) = mirrored(&format!("http://{address}")).await;
    append(&log, &numbered(&world, 0..20)).await;
    forward_for(&world.context, Duration::from_millis(300)).await;
    // Ingestion goes on meanwhile, and the log keeps what the mirror needs.
    tokio::select! {
        () = run_mirror(world.context.clone(), options()) => unreachable!(),
        () = drain(&world.context, fast()) => {}
    }
    assert_eq!(support::stored(&world.context, &world.team).await.len(), 20);
    assert_eq!(log.bounds(Stream::Events).await.unwrap(), 0..20);

    let listener = std::net::TcpListener::bind(address).unwrap();
    let server = MockServer::builder().listener(listener).start().await;
    // It is still starting.
    answers(&server, 503, 2).await;
    answers(&server, 404, 1).await;
    accepts(&server).await;
    append(&log, &numbered(&world, 20..30)).await;
    forward(&world.context, Stream::Events).await;
    let taken = taken(&server).await;
    assert_eq!(taken[taken.len() - 30..], (0..30).collect::<Vec<_>>());
    assert_eq!(
        log.bounds(Stream::Events).await.unwrap(),
        30..30,
        "the log is free again"
    );
}

#[tokio::test]
async fn restarts_leave_no_gap() {
    let server = MockServer::start().await;
    accepts(&server).await;
    let (world, log) = mirrored(&server.uri()).await;
    for part in 0..20 {
        append(&log, &numbered(&world, part * 10..part * 10 + 10)).await;
        let time = Duration::from_micros(rand::random_range(100..12_000));
        forward_for(&world.context, time).await;
    }
    forward(&world.context, Stream::Events).await;
    let mut taken = taken(&server).await;
    // Repeats have the same uuid, so the old side keeps one.
    taken.sort_unstable();
    taken.dedup();
    assert_eq!(taken, (0..200).collect::<Vec<_>>());
}

#[tokio::test]
async fn it_waits_as_long_as_the_old_side_asks() {
    let server = MockServer::start().await;
    let busy = ResponseTemplate::new(429).insert_header("retry-after", "1");
    Mock::given(method("POST"))
        .respond_with(busy)
        .up_to_n_times(1)
        .mount(&server)
        .await;
    accepts(&server).await;
    let (mut world, log) = mirrored(&server.uri()).await;
    append(&log, &numbered(&world, 0..1)).await;
    // The longest wait is 5 times the longest backoff, so 300 ms here.
    let started = Instant::now();
    forward(&world.context, Stream::Events).await;
    assert!(started.elapsed() >= Duration::from_millis(300));
    world.context.log = Arc::new(MemoryLog::default());
}

#[tokio::test]
async fn one_bad_event_does_not_hold_up_the_others() {
    let server = MockServer::start().await;
    let respond = |request: &Request| {
        let body = body(request);
        let mut events = body["batch"].as_array().unwrap().iter();
        let bad = events.any(|e| [13, 14, 40].contains(&e["properties"]["n"].as_u64().unwrap()));
        ResponseTemplate::new(if bad { 400 } else { 200 })
    };
    Mock::given(path("/batch/"))
        .respond_with(respond)
        .mount(&server)
        .await;
    let (world, log) = mirrored(&server.uri()).await;
    append(&log, &numbered(&world, 0..60)).await;
    forward(&world.context, Stream::Events).await;
    let requests = server.received_requests().await.unwrap();
    let mut accepted = vec![];
    let mut refused_alone = vec![];
    for request in &requests {
        let body = body(request);
        let events = body["batch"].as_array().unwrap();
        let numbers = events
            .iter()
            .map(|e| e["properties"]["n"].as_u64().unwrap());
        let numbers: Vec<_> = numbers.collect();
        if !numbers.iter().any(|n| [13, 14, 40].contains(n)) {
            accepted.extend(numbers);
        } else if numbers.len() == 1 {
            refused_alone.extend(numbers);
        }
    }
    let expected: Vec<_> = (0..60).filter(|n| ![13, 14, 40].contains(n)).collect();
    assert_eq!(accepted, expected, "each once and in order");
    assert_eq!(refused_alone, [13, 14, 40], "each tried once alone");
    let sample = events_uuid(&world, 13);
    let reported: Option<i64> = sqlx::query_scalar(
        "SELECT count FROM ingestion_warnings WHERE type = 'mirror_refused' AND team_id IS NULL \
         AND last_seen_at IS NOT NULL",
    )
    .fetch_optional(&world.context.postgres)
    .await
    .unwrap();
    assert!(reported.unwrap() >= 3, "{sample}");
}

fn events_uuid(world: &World, n: u32) -> Uuid {
    event(&world.team, "e", "d", n, &json!({})).uuid
}

#[tokio::test]
async fn recordings_are_sent_once_and_in_order() {
    let server = MockServer::start().await;
    answers(&server, 503, 3).await;
    accepts(&server).await;
    let (world, log) = mirrored(&server.uri()).await;
    let repeated = recording(&world, "a", "a0");
    let mut records = vec![repeated.clone(), repeated];
    records.extend(
        (1..20).map(|n| recording(&world, if n % 2 == 0 { "a" } else { "b" }, &format!("w{n}"))),
    );
    log.append(Stream::Replay, records).await.unwrap();
    forward(&world.context, Stream::Replay).await;
    let all = recordings(&server).await;
    // The first three answers were "later".
    let taken = &all[3..];
    assert_eq!(taken.len(), 20, "{all:?}");
    let session = |even: bool| {
        let own = taken
            .iter()
            .filter(move |w| w[1..].parse::<u32>().unwrap() % 2 == u32::from(!even));
        own.cloned().collect::<Vec<_>>()
    };
    let expected = |from: u32| {
        (from..20)
            .step_by(2)
            .map(|n| format!("w{n}"))
            .collect::<Vec<_>>()
    };
    assert_eq!(session(true)[0], "a0");
    assert_eq!(session(true)[1..], expected(2));
    assert_eq!(session(false), expected(1));
}

/// The old side would play a recording twice, so one that may have arrived is not
/// sent again.
#[tokio::test]
async fn a_recording_without_an_answer_is_not_repeated() {
    let server = MockServer::start().await;
    let slow = ResponseTemplate::new(200).set_delay(Duration::from_secs(5));
    Mock::given(method("POST"))
        .respond_with(slow)
        .up_to_n_times(1)
        .mount(&server)
        .await;
    accepts(&server).await;
    let (world, log) = mirrored(&server.uri()).await;
    log.append(Stream::Replay, vec![recording(&world, "a", "w1")])
        .await
        .unwrap();
    forward(&world.context, Stream::Replay).await;
    log.append(Stream::Replay, vec![recording(&world, "a", "w2")])
        .await
        .unwrap();
    forward(&world.context, Stream::Replay).await;
    assert_eq!(recordings(&server).await, ["w1", "w2"]);
}

#[tokio::test]
async fn a_crash_while_sending_recordings() {
    let server = MockServer::start().await;
    let slow = ResponseTemplate::new(200).set_delay(Duration::from_secs(5));
    Mock::given(method("POST"))
        .respond_with(slow)
        .up_to_n_times(1)
        .mount(&server)
        .await;
    accepts(&server).await;
    let (world, log) = mirrored(&server.uri()).await;
    log.append(Stream::Replay, vec![recording(&world, "a", "w1")])
        .await
        .unwrap();
    // Dies while the request is on its way.
    forward_for(&world.context, Duration::from_millis(250)).await;
    assert!(
        log.position(Stream::Replay, Consumer::Mirror)
            .await
            .unwrap()
            .prepared
            .is_some()
    );
    log.append(Stream::Replay, vec![recording(&world, "a", "w2")])
        .await
        .unwrap();
    forward(&world.context, Stream::Replay).await;
    assert_eq!(recordings(&server).await, ["w1", "w2"]);

    // Dies while the old side is away: nothing was taken, so nothing is left out.
    let (world, log) = mirrored("http://127.0.0.1:9").await;
    log.append(Stream::Replay, vec![recording(&world, "a", "w3")])
        .await
        .unwrap();
    for _ in 0..5 {
        let time = Duration::from_millis(rand::random_range(100..200));
        forward_for(&world.context, time).await;
    }
    let mut config = (*world.context.config).clone();
    config.mirror.as_mut().unwrap().url = server.uri();
    let context = Context {
        config: Arc::new(config),
        ..world.context.clone()
    };
    forward(&context, Stream::Replay).await;
    let position = log
        .position(Stream::Replay, Consumer::Mirror)
        .await
        .unwrap();
    assert_eq!(position.committed, 1);
    // Rarely the last of the five died between `prepare` and the failed connection.
    let all = recordings(&server).await;
    assert!(all.len() == 3 || all.len() == 2, "{all:?}");
}

/// Otherwise capture would have to refuse new events.
#[tokio::test]
async fn the_mirror_gives_way_when_the_log_fills_up() {
    let (mut world, log) = mirrored("http://127.0.0.1:9").await;
    let mut config = (*world.context.config).clone();
    config.log_max_bytes = 10_000;
    world.context.config = Arc::new(config);
    append(&log, &numbered(&world, 0..100)).await;
    log.register(Stream::Events, Consumer::Mirror, Start::Oldest)
        .await
        .unwrap();
    drain(&world.context, fast()).await;
    let position = async || {
        log.position(Stream::Events, Consumer::Mirror)
            .await
            .unwrap()
            .committed
    };
    let directory = world.directory.path().join("log/events");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("1"), vec![0; 7_900]).unwrap();
    forward_for(&world.context, Duration::from_millis(400)).await;
    assert_eq!(position().await, 0, "there is room");
    std::fs::write(directory.join("2"), vec![0; 200]).unwrap();
    forward_for(&world.context, Duration::from_millis(50)).await;
    assert_eq!(position().await, 50, "half of it");
    forward_for(&world.context, Duration::from_millis(1500)).await;
    assert_eq!(position().await, 100);
    let given_up: i64 =
        sqlx::query_scalar("SELECT count FROM ingestion_warnings WHERE type = 'mirror_given_up'")
            .fetch_one(&world.context.postgres)
            .await
            .unwrap();
    assert!(given_up >= 100);
}

#[tokio::test]
async fn without_a_mirror_the_log_keeps_nothing_for_it() {
    let (world, log) = mirrored("http://127.0.0.1:9").await;
    append(&log, &numbered(&world, 0..5)).await;
    forward_for(&world.context, Duration::from_millis(100)).await;
    let mut config = (*world.context.config).clone();
    config.mirror = None;
    let context = Context {
        config: Arc::new(config),
        ..world.context.clone()
    };
    forward_for(&context, Duration::from_millis(100)).await;
    let position = log.position(Stream::Events, Consumer::Mirror).await;
    assert!(matches!(position, Err(LogError::NotRegistered)));
}

#[tokio::test]
async fn the_rate_is_limited() {
    let server = MockServer::start().await;
    accepts(&server).await;
    let (world, log) = mirrored(&server.uri()).await;
    append(&log, &numbered(&world, 0..100)).await;
    let options = MirrorOptions {
        events_per_second: 100,
        batch_bytes: 2_000,
        ..options()
    };
    let run = run_mirror(world.context.clone(), options);
    assert!(
        tokio::time::timeout(Duration::from_millis(500), run)
            .await
            .is_err()
    );
    let count = taken(&server).await.len();
    assert!((20..=70).contains(&count), "{count} in half a second");
}
