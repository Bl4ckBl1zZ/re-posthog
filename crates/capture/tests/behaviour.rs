//! What the fixtures cannot show: failures of the log, bad connections and limits.

#![allow(clippy::unwrap_used, reason = "tests may panic")]

mod common;

use std::convert::Infallible;
use std::io::Write as _;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use app_capture::Settings;
use app_core::log::{LogError, Stream};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine as _;
use bytes::Bytes;
use common::{
    TOKEN, TestLog, batch_v1, event, events, post, post_v1, recording, replays, send, text,
};
use flate2::Compression;
use flate2::write::GzEncoder;
use futures::StreamExt as _;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep, timeout};
use uuid::Uuid;

const V0_PATHS: [&str; 6] = ["/e", "/i/v0/e", "/batch", "/capture", "/track", "/engage"];

fn server(log: &Arc<TestLog>) -> Router {
    server_with(log, Settings::default())
}

fn server_with(log: &Arc<TestLog>, settings: Settings) -> Router {
    common::router(&common::context(log.clone(), 0), settings)
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

/// A body whose parts arrive with a pause before each one.
fn slow(parts: Vec<&'static str>, pause: Duration) -> Body {
    let parts = futures::stream::iter(parts).then(move |part| async move {
        sleep(pause).await;
        Ok::<_, Infallible>(Bytes::from(part))
    });
    Body::from_stream(parts)
}

#[tokio::test]
async fn every_path_works_with_and_without_a_slash() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    let mut sent = 0;
    for path in V0_PATHS {
        for path in [path.to_owned(), format!("{path}/")] {
            let answer = text(send(&server, post(&path, event("a"))).await).await;
            assert_eq!(
                answer,
                (StatusCode::OK, r#"{"status":"Ok"}"#.into()),
                "{path}"
            );
            sent += 1;
            assert_eq!(events(&*log).await.len(), sent);
        }
    }
    for path in ["/s", "/s/"] {
        let answer = send(&server, post(path, recording("[]"))).await;
        assert_eq!(answer.status(), 200);
    }
    assert_eq!(replays(&*log).await.len(), 2);
}

#[tokio::test]
async fn nothing_is_acknowledged_before_the_append_returned() {
    let log = Arc::new(TestLog::closed());
    let server = server(&log);
    for request in [
        post("/e", event("a")),
        post("/s", recording("[]")),
        post_v1(batch_v1(&["a"])),
    ] {
        let mut answer = Box::pin(send(&server, request));
        let early = timeout(Duration::from_millis(100), &mut answer).await;
        assert!(early.is_err(), "answered before the log did");
        log.gate.add_permits(1);
        let answer = timeout(Duration::from_secs(10), answer).await.unwrap();
        assert_eq!(answer.status(), 200);
    }
}

#[tokio::test]
async fn a_log_that_fails_makes_clients_retry() {
    type Refuse = fn(Stream, &[Bytes]) -> Option<LogError>;
    let failures: [(Refuse, &str); 3] = [
        (|_, _| Some(LogError::Full), "30"),
        (|_, _| Some(LogError::Unavailable("fsync".into())), "30"),
        (|_, _| Some(LogError::Io(std::io::Error::other("x"))), "1"),
    ];
    for (refuse, seconds) in failures {
        let log = Arc::new(TestLog::refusing(refuse));
        let server = server(&log);
        for path in V0_PATHS {
            let answer = send(&server, post(path, event("a"))).await;
            assert_eq!(answer.headers()["retry-after"], "30");
            let expected = (
                StatusCode::SERVICE_UNAVAILABLE,
                "transient error, please retry".into(),
            );
            assert_eq!(text(answer).await, expected);
        }
        let answer = send(&server, post("/s?beacon=1", recording("[]"))).await;
        assert_eq!(
            (
                answer.status().as_u16(),
                &answer.headers()["retry-after"] == "30"
            ),
            (503, true)
        );

        let answer = send(&server, post_v1(batch_v1(&["a", "b", ""]))).await;
        assert_eq!(answer.headers()["retry-after"], *seconds);
        let (status, body) = text(answer).await;
        assert_eq!(status, 200);
        let results = &serde_json::from_str::<Value>(&body).unwrap()["results"];
        let retry = json!({"result": "retry", "details": "not_persisted"});
        assert_eq!(
            results.as_object().unwrap().len(),
            3,
            "every event is listed"
        );
        assert_eq!(results[Uuid::from_u128(1).to_string()], retry);
        assert_eq!(results[Uuid::from_u128(2).to_string()], retry);
        assert_eq!(results[Uuid::from_u128(3).to_string()]["result"], "drop");
    }
}

#[tokio::test]
async fn a_request_is_one_append() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    let names: Vec<String> = (0..500).map(|n| format!("event {n}")).collect();
    let all = format!(
        "[{}]",
        names.iter().map(|n| event(n)).collect::<Vec<_>>().join(",")
    );
    assert_eq!(send(&server, post("/batch", all)).await.status(), 200);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    assert_eq!(send(&server, post_v1(batch_v1(&names))).await.status(), 200);
    assert_eq!(log.appends.load(Ordering::SeqCst), 2);
    let stored: Vec<String> = events(&*log).await.into_iter().map(|e| e.event).collect();
    assert_eq!(stored, [names.clone(), names].concat(), "in order");
}

#[tokio::test]
async fn properties_keep_their_bytes() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    let sent =
        r#"{ "b" : 12345678901234567890.10,"a":"\u0000\u001f\u008b\/", "b":[1.0 , 1e2],"c":{}}"#;
    let body =
        format!(r#"{{"token":"{TOKEN}","event":"a","distinct_id":"d","properties":{sent}}}"#);
    assert_eq!(send(&server, post("/e", body)).await.status(), 200);
    assert_eq!(events(&*log).await[0].properties.get(), sent);

    let body = format!(
        r#"{{"token":"{TOKEN}","event":"a","distinct_id":"d","$set":{{"x":1.0,"y":2}},
        "properties":{{"$set":{{"y":1,"z":1e2}},"k":1.0}}}}"#
    );
    assert_eq!(send(&server, post("/e", body)).await.status(), 200);
    let merged = r#"{"k":1.0,"$set":{"z":1e2,"x":1.0,"y":2}}"#;
    assert_eq!(events(&*log).await[1].properties.get(), merged);
}

#[tokio::test]
async fn recordings_keep_binary_strings() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    // Compressed by the recorder, one character per byte: escaped and as it is.
    let binary: String = gzip(b"[{\"id\":1}]")
        .iter()
        .map(|&b| char::from(b))
        .collect();
    let escaped = serde_json::to_string(&binary).unwrap();
    let nested = format!("{}1{}", "[".repeat(200), "]".repeat(200));
    let items = format!(
        r#"[{{"type":2,"cv":"2024-10","data":{escaped}}} , {{"a":"\u0000\u0001\u00ff","b":{nested}}}]"#
    );
    let body = gzip(recording(&items).as_bytes());
    assert_eq!(send(&server, post("/s/", body)).await.status(), 200);
    let stored = replays(&*log).await;
    assert_eq!(stored[0].items.get(), items);
}

#[tokio::test]
async fn a_retry_has_the_same_event_keys() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    let uuid = Uuid::now_v7();
    let body = format!(
        r#"{{"token":"{TOKEN}","event":"$pageview","distinct_id":"d","uuid":"{uuid}",
        "timestamp":"2025-07-01T11:00:00Z","properties":{{"$heatmap_data":{{"u":[]}}}}}}"#
    );
    for _ in 0..2 {
        assert_eq!(send(&server, post("/e", body.clone())).await.status(), 200);
    }
    let stored = events(&*log).await;
    let keys: Vec<_> = stored
        .iter()
        .map(|e| (&e.event, e.uuid, e.timestamp))
        .collect();
    assert_eq!(keys.len(), 4);
    assert_eq!(keys[0..2], keys[2..4]);
    assert_eq!(
        (keys[0].0.as_str(), keys[1].0.as_str()),
        ("$pageview", "$$heatmap")
    );
    assert_ne!(keys[0].1, keys[1].1);
}

#[tokio::test]
async fn a_client_that_leaves_while_sending_stores_nothing() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    for path in ["/e", "/s", "/i/v1/analytics/events"] {
        let parts = [
            Ok(Bytes::from("{\"event\":")),
            Err(std::io::Error::other("reset")),
        ];
        let mut request = post_v1(Body::from_stream(futures::stream::iter(parts)));
        *request.uri_mut() = path.parse().unwrap();
        let status = send(&server, request).await.status();
        assert!(status.is_client_error(), "{path}: {status}");
    }
    assert_eq!(log.appends.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_append_goes_on_when_the_client_leaves() {
    let log = Arc::new(TestLog::closed());
    let server = server(&log);
    let answer = send(&server, post("/e", event("a")));
    assert!(timeout(Duration::from_millis(100), answer).await.is_err());
    log.gate.add_permits(1);
    let stored = async {
        while events(&*log).await.is_empty() {
            sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(Duration::from_secs(10), stored).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn slow_bodies() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    let whole = vec![
        r#"{"event":"a","dis"#,
        r#"tinct_id":"d","tok"#,
        r#"en":"phc_test"}"#,
    ];
    let steady = slow(whole.clone(), Duration::from_secs(20));
    assert_eq!(send(&server, post("/e", steady)).await.status(), 200);
    assert_eq!(events(&*log).await.len(), 1);

    let stalled = slow(whole.clone(), Duration::from_secs(31));
    let answer = send(&server, post("/e", stalled)).await;
    assert_eq!(answer.headers()["retry-after"], "30");
    assert_eq!(
        answer.status(),
        503,
        "a 4xx would make browsers drop the events"
    );

    let stalled = slow(whole, Duration::from_secs(31));
    let answer = send(&server, post_v1(stalled)).await;
    assert_eq!(answer.headers()["retry-after"], "1");
    let (status, body) = text(answer).await;
    assert_eq!(status, 408);
    assert!(body.contains("body_read_timeout"), "{body}");

    let start = Instant::now();
    let dripping = slow(vec![" "; 1000], Duration::from_secs(1));
    assert_eq!(send(&server, post("/e", dripping)).await.status(), 503);
    assert!(
        start.elapsed() < Duration::from_secs(130),
        "there is a limit for the whole body"
    );
    assert_eq!(events(&*log).await.len(), 1);
}

#[tokio::test]
async fn bodies_in_flight_are_limited() {
    let log = Arc::new(TestLog::closed());
    let settings = Settings {
        // Enough for one of them, but not for what two need together.
        in_flight_bytes: 1_000_000,
        ..Settings::default()
    };
    let server = server_with(&log, settings);
    let text = |size: usize| "x".repeat(size);
    let v0 = || {
        let text = text(200_000);
        let properties = format!(r#"{{"a":"{text}"}}"#);
        let body = format!(
            r#"{{"event":"a","distinct_id":"d","token":"{TOKEN}","properties":{properties}}}"#
        );
        post("/e", body)
    };
    let v1 = || {
        let mut body: Value = serde_json::from_str(&batch_v1(&["a"])).unwrap();
        body["batch"][0]["properties"] = json!({"a": text(200_000)});
        post_v1(body.to_string())
    };
    let replay = || post("/s", recording(&format!(r#"["{}"]"#, text(170_000))));
    // Its record is in memory until the log has it.
    let first = tokio::spawn({
        let (server, request) = (server.clone(), v0());
        async move { send(&server, request).await.status() }
    });
    while log.appends.load(Ordering::SeqCst) == 0 {
        sleep(Duration::from_millis(5)).await;
    }
    for request in [v0(), v1(), replay()] {
        let path = request.uri().path().to_owned();
        let answer = send(&server, request).await;
        assert_eq!(answer.status(), 503, "{path}");
        assert_eq!(answer.headers()["retry-after"], "30");
    }

    log.gate.add_permits(100);
    assert_eq!(first.await.unwrap(), 200);
    for _ in 0..20 {
        for request in [v0(), v1(), replay()] {
            let answer = send(&server, request).await;
            assert_eq!(answer.status(), 200, "all memory was given back");
        }
    }
}

#[tokio::test]
async fn bombs_are_refused() {
    let log = Arc::new(TestLog::default());
    let server = server(&log);
    let zeros = vec![b' '; 60 * 1024 * 1024];
    let bomb = gzip(&zeros);
    let base64 = base64::engine::general_purpose::STANDARD.encode(&bomb);
    let too_large = StatusCode::PAYLOAD_TOO_LARGE;
    assert_eq!(
        send(&server, post("/e", bomb.clone())).await.status(),
        too_large
    );
    assert_eq!(send(&server, post("/e", base64)).await.status(), too_large);
    assert_eq!(
        send(&server, post("/s", bomb.clone())).await.status(),
        too_large
    );

    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), Compression::fast());
    zlib.write_all(&zeros).unwrap();
    let mut brotli = brotli::CompressorWriter::new(Vec::new(), 4096, 1, 22);
    brotli.write_all(&zeros).unwrap();
    for (encoding, body) in [
        ("gzip", bomb),
        ("deflate", zlib.finish().unwrap()),
        ("br", brotli.into_inner()),
        ("zstd", zstd::encode_all(&zeros[..], 1).unwrap()),
    ] {
        let mut request: Request<Body> = post_v1(body);
        request
            .headers_mut()
            .insert("content-encoding", encoding.parse().unwrap());
        assert_eq!(
            send(&server, request).await.status(),
            too_large,
            "{encoding}"
        );
    }

    let long = post("/batch", vec![b' '; 21 * 1024 * 1024]);
    assert_eq!(send(&server, long).await.status(), too_large);
    let many = format!("[{}{{}}]", "{},".repeat(200_000));
    assert_eq!(
        send(&server, post("/batch", many)).await.status(),
        too_large
    );
    let many = format!(
        r#"{{"created_at":"","batch":[{}{{}}]}}"#,
        "{},".repeat(200_000)
    );
    assert_eq!(send(&server, post_v1(many)).await.status(), too_large);

    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let nested = event("a").replace("\"d\"", &deep);
    assert_eq!(send(&server, post("/e", nested)).await.status(), 400);
    let nested = post("/s", recording(&deep));
    assert_eq!(send(&server, nested).await.status(), 400);
    let nested = batch_v1(&["a"]).replace(
        "\"event\"",
        &format!("\"properties\":{{\"a\":{deep}}},\"event\""),
    );
    let (_, body) = text(send(&server, post_v1(nested)).await).await;
    // PostHog has no limit there, and who reads the event must cope.
    assert!(body.contains(r#""result":"ok""#), "{body}");
    let stored = events(&*log).await;
    assert_eq!(stored.len(), 1, "nothing else was stored");
    let read = app_core::event::read_properties(&stored[0].properties);
    assert!(read["a"].is_array());
}

#[tokio::test]
async fn events_have_the_address_that_a_tunnel_tells() {
    let log = Arc::new(TestLog::default());
    let mut context = common::context(log.clone(), 1);
    let mut config = (*context.config).clone();
    config.client_ip_header = Some("CF-Connecting-IP".parse().unwrap());
    context.config = Arc::new(config);
    let server = common::router(&context, Settings::default());
    // A number of proxies that is wrong leaves only the connection, which is that of our own proxy.
    // Then the header can be from anybody.
    for proxies in [0, 2] {
        let log = Arc::new(TestLog::default());
        let mut config = (*context.config).clone();
        config.trusted_proxies = proxies;
        let mut context = common::context(log.clone(), proxies);
        context.config = Arc::new(config);
        let mut request = post("/e", event("a"));
        let headers = request.headers_mut();
        headers.insert("x-forwarded-for", "203.0.113.9".parse().unwrap());
        headers.insert("cf-connecting-ip", "198.51.100.7".parse().unwrap());
        let server = common::router(&context, Settings::default());
        assert_eq!(send(&server, request).await.status(), 200);
        let ip = events(&*log).await[0].ip.unwrap();
        assert_eq!(ip.to_string(), "127.0.0.1", "{proxies} proxies");
    }
    // Who sends, what the header says, and what counts.
    let cases = [
        ("10.0.1.5", "198.51.100.7", "198.51.100.7"),
        ("10.0.1.5", "2001:db8::7", "2001:db8::7"),
        ("10.0.1.5", "nobody", "10.0.1.5"),
        ("203.0.113.9", "198.51.100.7", "203.0.113.9"),
        // The client wrote the first one.
        ("10.0.1.5, 203.0.113.9", "198.51.100.7", "203.0.113.9"),
    ];
    for (chain, told, _) in cases {
        for mut request in [post("/e", event("a")), post_v1(batch_v1(&["a"]))] {
            let headers = request.headers_mut();
            headers.insert("x-forwarded-for", chain.parse().unwrap());
            headers.insert("cf-connecting-ip", told.parse().unwrap());
            assert_eq!(send(&server, request).await.status(), 200, "{chain}");
        }
    }
    let stored = events(&*log).await;
    let ips: Vec<_> = stored.iter().map(|e| e.ip.unwrap().to_string()).collect();
    let expected: Vec<_> = cases.iter().flat_map(|(_, _, ip)| [*ip, *ip]).collect();
    assert_eq!(ips, expected);
}

#[tokio::test]
async fn a_strange_forwarded_address_is_not_an_error() {
    let log = Arc::new(TestLog::default());
    let server = common::router(&common::context(log.clone(), 1), Settings::default());
    let chains = [
        ("192.0.2.8:4711", "192.0.2.8"),
        ("1.1.1.1, [2001:db8::1]:443", "2001:db8::1"),
        ("192.0.2.8, unknown", "127.0.0.1"),
        ("", "127.0.0.1"),
    ];
    for (chain, _) in chains {
        for mut request in [post("/e", event("a")), post_v1(batch_v1(&["a"]))] {
            let headers = request.headers_mut();
            headers.insert("x-forwarded-for", chain.parse().unwrap());
            assert_eq!(send(&server, request).await.status(), 200, "{chain}");
        }
    }
    let stored = events(&*log).await;
    let ips: Vec<_> = stored.iter().map(|e| e.ip.unwrap().to_string()).collect();
    let expected: Vec<_> = chains.iter().flat_map(|(_, ip)| [*ip, *ip]).collect();
    assert_eq!(ips, expected);
}
