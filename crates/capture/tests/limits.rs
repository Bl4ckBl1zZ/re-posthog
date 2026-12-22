//! Requests that use much of something: memory, time, or patience.

#![allow(clippy::unwrap_used, reason = "tests may panic")]

mod common;

use std::io::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use app_capture::Settings;
use axum::Router;
use axum::body::Body;
use axum::http::StatusCode;
use bytes::Bytes;
use common::{
    TOKEN, TestLog, batch_v1, connect, event, events, listen, post, post_v1, recording, replays,
    send, text,
};
use flate2::Compression;
use flate2::write::GzEncoder;
use futures::StreamExt as _;
use futures::future::join_all;
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

const V1: &str = "/i/v1/analytics/events";

fn server(log: &Arc<TestLog>, in_flight_bytes: usize) -> Router {
    let settings = Settings {
        in_flight_bytes,
        ..Settings::default()
    };
    common::router(&common::context(log.clone(), 0), settings)
}

const MIB: usize = 1024 * 1024;
const DEFAULT: usize = 256 * MIB;

fn v1_event(uuid: u128, properties: &str) -> String {
    let uuid = Uuid::from_u128(uuid);
    format!(
        r#"{{"event":"a","distinct_id":"d","uuid":"{uuid}","timestamp":"2025-07-01T11:00:00Z","properties":{properties}}}"#
    )
}

fn v1_batch(events: &[String]) -> String {
    let events = events.join(",");
    format!(r#"{{"created_at":"2025-07-01T12:00:00Z","batch":[{events}]}}"#)
}

#[tokio::test]
async fn slow_uploads_do_not_keep_others_out() {
    let log = Arc::new(TestLog::default());
    let address = listen(server(&log, DEFAULT)).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = |path: &str| format!("http://{address}{path}");

    // They announce much and send little, or stop in the middle.
    let mut slow = Vec::new();
    for path in ["/e", "/s", V1] {
        for start in [vec![b'{'], vec![b' '; 300_000]] {
            let many = (0..12).map(|_| connect(address, path, 9_000_000, &start));
            slow.extend(join_all(many).await);
        }
    }
    sleep(Duration::from_millis(300)).await;
    let answer = client.post(url("/e")).body(event("a")).send().await;
    assert_eq!(answer.unwrap().status(), 200);

    sleep(Duration::from_millis(2200)).await;
    let large = recording(&format!(r#"["{}"]"#, "x".repeat(8_000_000)));
    let answer = client.post(url("/s")).body(large).send().await;
    assert_eq!(answer.unwrap().status(), 200, "large ones get in as well");
    assert_eq!(slow.len(), 72);
}

#[tokio::test]
async fn large_recordings_do_not_make_each_other_fail() {
    let log = Arc::new(TestLog::default());
    let server = server(&log, DEFAULT);
    let mut number = 1_u64;
    let mut text = String::new();
    while text.len() < 15 * MIB {
        number = number
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        text.push_str(&format!("<div class=c{number:x}>text</div>"));
    }
    let body = recording(&format!(r#"["{text}"]"#));
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(body.as_bytes()).unwrap();
    let body = Bytes::from(encoder.finish().unwrap());
    let sent = (0..4).map(|_| {
        let (server, request) = (server.clone(), post("/s", body.clone()));
        tokio::spawn(async move { send(&server, request).await.status() })
    });
    for status in join_all(sent).await {
        assert_eq!(status.unwrap(), 200, "{} bytes", body.len());
    }
}

#[tokio::test]
async fn an_event_can_be_as_large_as_in_posthog() {
    let log = Arc::new(TestLog::default());
    let server = server(&log, DEFAULT);
    let fits = format!(r#"{{"a":"{}"}}"#, "x".repeat(998_000));
    let too_big = format!(r#"{{"a":"{}"}}"#, "x".repeat(1_000_000));
    // Quotes count twice, since PostHog puts JSON into a JSON string.
    let quotes = format!(r#"{{"a":[{}1]}}"#, r#""","#.repeat(250_000));
    // PostHog writes the properties again on the older endpoints, without spaces.
    let spaces = format!(r#"{{{}"a":1}}"#, " ".repeat(1_100_000));

    for (properties, status) in [
        (&fits, 200),
        (&too_big, 413),
        (&quotes, 413),
        (&spaces, 200),
    ] {
        let before = events(&*log).await.len();
        let event = |name, properties: &str| {
            format!(r#"{{"event":"{name}","distinct_id":"d","properties":{properties}}}"#)
        };
        let batch = [
            event("small", "{}"),
            event("large", properties),
            event("small", "{}"),
        ];
        let body = format!(r#"{{"api_key":"{TOKEN}","batch":[{}]}}"#, batch.join(","));
        let (found, text) = text(send(&server, post("/batch", body)).await).await;
        assert_eq!(found, status, "{text}");
        assert_eq!(
            text.starts_with("maximum event size exceeded"),
            status == 413
        );
        let stored = events(&*log).await[before..].to_vec();
        let names: Vec<_> = stored.iter().map(|event| event.event.as_str()).collect();
        // The others are stored, as in PostHog.
        let expected = if status == 200 {
            vec!["small", "large", "small"]
        } else {
            vec!["small", "small"]
        };
        assert_eq!(names, expected);
    }

    let before = events(&*log).await.len();
    let batch = [&fits, &too_big, &quotes, &spaces, &"{}".to_owned()];
    let batch: Vec<_> = (1..).zip(batch).map(|(n, p)| v1_event(n, p)).collect();
    let (status, text) = text(send(&server, post_v1(v1_batch(&batch))).await).await;
    assert_eq!(status, 200, "{text}");
    let answer: Value = serde_json::from_str(&text).unwrap();
    let results = answer["results"].as_object().unwrap().values();
    let too_big = json!({"result": "drop", "details": "event_too_big"});
    let ok = json!({"result": "ok"});
    let expected = [&ok, &too_big, &too_big, &too_big, &ok];
    assert!(results.eq(expected), "{text}");
    assert_eq!(events(&*log).await.len(), before + 2);

    let items = format!(r#"["{}"]"#, "x".repeat(5_000_000));
    let answer = send(&server, post("/s", recording(&items))).await;
    assert_eq!(answer.status(), 200, "recordings have other limits");
}

#[tokio::test]
async fn v1_takes_any_nesting() {
    let log = Arc::new(TestLog::default());
    let server = server(&log, DEFAULT);
    let batch: Vec<_> = [126, 200, 5000]
        .into_iter()
        .map(|depth| {
            let properties = format!("{}1{}", r#"{"a":"#.repeat(depth), "}".repeat(depth));
            v1_event(depth as u128, &properties)
        })
        .collect();
    let (_, text) = text(send(&server, post_v1(v1_batch(&batch))).await).await;
    assert_eq!(text.matches(r#"{"result":"ok"}"#).count(), 3, "{text}");
    let stored = events(&*log).await;
    assert_eq!(stored[2].properties.get().matches('{').count(), 5000);
}

#[tokio::test]
async fn tiny_events_count_too() {
    let log = Arc::new(TestLog::default());
    let server = server(&log, 16 * MIB);
    let v0 = |count| {
        let events = vec![r#"{"event":"a","distinct_id":"d"}"#; count].join(",");
        post(
            "/batch",
            format!(r#"{{"token":"{TOKEN}","batch":[{events}]}}"#),
        )
    };
    let v1 = |count| {
        let events: Vec<_> = (1..=count).map(|n| v1_event(n as u128, "{}")).collect();
        post_v1(v1_batch(&events))
    };
    let replay = |count| {
        let part = recording("[]");
        let parts = vec![&part[1..part.len() - 1]; count].join(",");
        post("/s", format!("[{parts}]"))
    };
    for count in [1000, 20_000] {
        let status = if count == 1000 { 200 } else { 413 };
        for request in [v0(count), v1(count), replay(count)] {
            let path = request.uri().path().to_owned();
            assert_eq!(send(&server, request).await.status(), status, "{path}");
        }
    }
    assert_eq!(events(&*log).await.len(), 2000);
}

/// 503 would make the client send it again for ever.
#[tokio::test]
async fn what_never_fits_is_not_asked_for_again() {
    let log = Arc::new(TestLog::default());
    let server = server(&log, DEFAULT);
    let padding = format!(r#"{{"a":"{}"}}"#, "x".repeat(320));
    let batch: Vec<_> = (1..=100_000).map(|n| v1_event(n, &padding)).collect();
    let batch = v1_batch(&batch);
    assert!(batch.len() > 40 * MIB);
    let mut request = post_v1(zstd::encode_all(batch.as_bytes(), 1).unwrap());
    let encoding = "zstd".parse().unwrap();
    request.headers_mut().insert("content-encoding", encoding);
    let (status, text) = text(send(&server, request).await).await;
    assert_eq!(status, 413, "{text}");
    assert!(text.contains("payload_too_large"), "{text}");
}

#[tokio::test]
async fn bodies_have_a_limit_on_the_wire() {
    let log = Arc::new(TestLog::default());
    let server = server(&log, DEFAULT);
    for (path, limit) in [("/e", 20 * MIB), ("/s", 25 * MIB), (V1, 10 * MIB)] {
        for announced in [true, false] {
            // Small when decompressed, so only this limit can refuse it.
            let mut body = zstd::encode_all(batch_v1(&["a"]).as_bytes(), 1).unwrap();
            body.resize(limit + 1, 0);
            let body = Bytes::from(body);
            let body = if announced {
                Body::from(body)
            } else {
                let parts: Vec<_> = body.chunks(MIB).map(Bytes::copy_from_slice).collect();
                let parts = parts.into_iter().map(Ok::<_, std::io::Error>);
                Body::from_stream(futures::stream::iter(parts))
            };
            let mut request = post_v1(body);
            *request.uri_mut() = path.parse().unwrap();
            if path == V1 {
                let encoding = "zstd".parse().unwrap();
                request.headers_mut().insert("content-encoding", encoding);
            }
            let (status, text) = text(send(&server, request).await).await;
            assert_eq!(status, 413, "{path} {text}");
            assert!(text.contains(&limit.to_string()), "{path} {text}");
        }
    }
}

#[tokio::test]
async fn recordings_have_limits_for_what_is_copied() {
    let log = Arc::new(TestLog::default());
    let server = server(&log, DEFAULT);
    let with = |key: &str, value: Value, items: usize| {
        let items = vec!["1"; items].join(",");
        let mut body: Value = serde_json::from_str(&recording(&format!("[{items}]"))).unwrap();
        body[0]["properties"][key] = value;
        post("/s", body.to_string())
    };
    let window = "$window_id";
    for (request, status) in [
        (with(window, json!("w".repeat(1024)), 1), 200),
        (with(window, json!("w".repeat(1025)), 1), 400),
        (with(window, json!(["w".repeat(1025)]), 1), 400),
        (with(window, json!("w"), 100_000), 200),
        (with(window, json!("w"), 100_001), 413),
    ] {
        let (found, text) = text(send(&server, request).await).await;
        assert_eq!(found, status, "{text}");
    }
    for key in ["$snapshot_source", "$lib", "$snapshot_host"] {
        let request = with(key, json!("ü".repeat(5000)), 1);
        assert_eq!(send(&server, request).await.status(), 200);
    }
    let stored = replays(&*log).await;
    let long = "ü".repeat(200);
    assert_eq!(stored[2].snapshot_source, long);
    assert_eq!(stored[3].library, long);
    assert_eq!(stored[4].host, Some(long));
}

/// Two installations that mirror to each other must not do it for ever.
#[tokio::test]
async fn what_a_mirror_sends_is_refused() {
    let log = Arc::new(TestLog::default());
    let server = server(&log, DEFAULT);
    let paths = ["/e", "/i/v0/e", "/batch", "/capture", "/track", "/engage"];
    let mut requests: Vec<_> = paths.map(|path| post(path, event("a"))).into();
    requests.push(post("/s", recording("[]")));
    requests.push(post_v1(batch_v1(&["a"])));
    for mut request in requests {
        let path = request.uri().path().to_owned();
        let value = "other".parse().unwrap();
        request.headers_mut().insert("x-mirrored-by", value);
        let (status, text) = text(send(&server, request).await).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
        assert!(
            text.contains("already sent on by a mirror"),
            "{path}: {text}"
        );
    }
    assert_eq!(log.appends.load(Ordering::SeqCst), 0);
}

/// Otherwise many clients see a connection reset, and not the answer.
#[tokio::test]
async fn refused_bodies_are_read_to_the_end() {
    let log = Arc::new(TestLog::default());
    let server = server(&log, DEFAULT);
    let full = common::router(
        &common::context(log.clone(), 0),
        Settings {
            in_flight_bytes: 10,
            ..Settings::default()
        },
    );
    for (server, path, header, status) in [
        (&server, "/e", ("content-type", "text/plain"), 400),
        (&server, "/s", ("content-type", "text/plain"), 400),
        (&server, V1, ("content-encoding", "gzip"), 400),
        (&server, V1, ("content-type", "text/plain"), 415),
        (&server, V1, ("x-mirrored-by", "other"), 400),
        (&server, "/e", ("x-mirrored-by", "other"), 400),
        (&full, "/e", ("content-type", "text/plain"), 413),
    ] {
        let read = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&read);
        // Starts like gzip, but is not.
        let parts = futures::stream::iter(0..50).map(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok::<_, std::io::Error>(Bytes::from([0x1f, 0x8b].repeat(500)))
        });
        let mut request = post_v1(Body::from_stream(parts));
        *request.uri_mut() = path.parse().unwrap();
        let value = header.1.parse().unwrap();
        request.headers_mut().insert(header.0, value);
        let answer = timeout(Duration::from_secs(4), send(server, request)).await;
        assert_eq!(answer.unwrap().status(), status, "{path} {header:?}");
        assert_eq!(read.load(Ordering::SeqCst), 50, "{path} {header:?}");
    }
}
