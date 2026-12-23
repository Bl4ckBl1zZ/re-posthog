//! Large requests wait for each other, and go on without their clients.

#![allow(clippy::unwrap_used, reason = "tests may panic")]

mod common;

use std::sync::Arc;
use std::time::Duration;

use app_capture::Settings;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::{
    TestLog, batch_v1, connect, connect_zstd, event, events, listen, post, recording, replays, send,
};
use tokio::io::AsyncWriteExt as _;
use tokio::sync::Semaphore;
use tokio::time::{sleep, timeout};

#[tokio::test]
async fn complete_requests_are_stored_without_their_client() {
    let log = Arc::new(TestLog::default());
    let decoding = Arc::new(Semaphore::new(0));
    let settings = Settings {
        decoding: Arc::clone(&decoding),
        ..Settings::default()
    };
    let server = common::router(&common::context(log.clone(), 0), settings);
    let address = listen(server.clone()).await;
    let large = |text: String| format!("{text}{}", " ".repeat(300_000)).into_bytes();
    let clients = [
        ("/e", large(event("a"))),
        ("/i/v1/analytics/events", large(batch_v1(&["b"]))),
        ("/s", large(recording("[]"))),
    ];
    let mut connections = Vec::new();
    for (path, body) in clients {
        connections.push(connect(address, path, body.len(), &body).await);
    }
    // Small when compressed, and it does not tell that it gets large.
    let hidden = zstd::encode_all(&large(batch_v1(&["c"]))[..], 3).unwrap();
    assert!(hidden.len() < 1000);
    let mut connection = connect_zstd(address, hidden.len()).await;
    connection.write_all(&hidden).await.unwrap();
    connections.push(connection);
    // All have arrived, and wait for their turn.
    sleep(Duration::from_millis(500)).await;
    assert_eq!(
        send(&server, post("/e", event("small"))).await.status(),
        200
    );
    // As old SDKs send it.
    let form = format!(
        "data={}",
        STANDARD.encode(event("wrapped")).replace('=', "%3D")
    );
    let mut form = post("/e", form);
    let kind = "application/x-www-form-urlencoded".parse().unwrap();
    form.headers_mut().insert("content-type", kind);
    let answer = timeout(Duration::from_secs(5), send(&server, form)).await;
    assert_eq!(answer.expect("it does not wait").status(), 200);
    assert_eq!(events(&*log).await.len(), 2, "small ones do not wait");
    drop(connections);
    sleep(Duration::from_millis(300)).await;

    decoding.add_permits(16);
    let stored = async {
        while events(&*log).await.len() < 5 || replays(&*log).await.is_empty() {
            sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(Duration::from_secs(10), stored).await.unwrap();
}

/// Each takes 4 at least. More would use memory that is not counted, on machines with
/// many cores.
#[test]
fn few_large_requests_are_decoded_at_once() {
    assert_eq!(Settings::default().decoding.available_permits(), 16);
}
