//! Large requests wait for each other, and go on without their clients.

#![allow(clippy::unwrap_used, reason = "tests may panic")]

mod common;

use std::sync::Arc;
use std::time::Duration;

use app_capture::Settings;
use common::{TestLog, batch_v1, connect, event, events, listen, post, recording, replays, send};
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
    // All have arrived, and wait for their turn.
    sleep(Duration::from_millis(500)).await;
    assert_eq!(
        send(&server, post("/e", event("small"))).await.status(),
        200
    );
    assert_eq!(events(&*log).await.len(), 1, "small ones do not wait");
    drop(connections);
    sleep(Duration::from_millis(300)).await;

    decoding.add_permits(1);
    let stored = async {
        while events(&*log).await.len() < 3 || replays(&*log).await.is_empty() {
            sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(Duration::from_secs(10), stored).await.unwrap();
}

/// More would use memory that is not counted, on machines with many cores.
#[test]
fn few_large_requests_are_decoded_at_once() {
    assert_eq!(Settings::default().decoding.available_permits(), 4);
}
