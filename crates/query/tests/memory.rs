//! How much memory large results need in the app. Alone in its process, so not part
//! of the normal run:
//! `cargo nextest run -p app-query --test memory --run-ignored only --no-capture`
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use app_core::testing::{self, FakeAuth, FakeTeams};
use app_query::engine::Engine;
use app_query::execute::Database;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use futures::StreamExt as _;
use serde_json::json;
use tower::ServiceExt as _;

/// As in the server: the usual one keeps the memory of a flood of requests.
#[cfg(not(target_env = "msvc"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

/// Memory of this process now, in MB.
fn used() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status
        .lines()
        .find(|line| line.starts_with("VmRSS"))
        .unwrap();
    line.split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u64>()
        .unwrap()
        / 1000
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "measures the memory of its process"]
async fn forty_large_results_at_once() {
    let mut context = common::context().await;
    let teams = FakeTeams(testing::teams().into_iter().map(Arc::new).collect());
    context.auth = Arc::new(FakeAuth(teams.clone()));
    context.teams = Arc::new(teams);
    // As in the server, which keeps up to 64 MiB of results.
    let engine = Engine::new(
        context.postgres.clone(),
        Database::of(&context),
        context.teams.clone(),
        context.persons.clone(),
        64 << 20,
    );
    context.query = Arc::new(engine);
    let shapes = [
        // Many small values: the largest that is allowed.
        "SELECT number, number + 1, number + 2, number + 3, number + 4, number + 5 FROM (SELECT arrayJoin(range(50000)) AS number) LIMIT 50000",
        // Longer texts.
        "SELECT repeat(toString(number), 40), number FROM (SELECT arrayJoin(range(45000)) AS number) LIMIT 45000",
        // One value of 400 MB.
        "SELECT groupArray(repeat('a', 4000)) FROM (SELECT arrayJoin(range(100000)) AS number)",
        // Too many small values in a few rows.
        "SELECT range(100000) FROM (SELECT arrayJoin(range(100)) AS number)",
    ];
    let start = used();
    let app = app_query::routes().split_for_parts().0.with_state(context);
    let requests = (0..40).map(|n| {
        let query = shapes[n % shapes.len()].replace("AS number", &format!("+ {n} AS number"));
        let request = Request::post("/api/environments/1/query/")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, "Test 1")
            .body(Body::from(
                json!({"query": {"kind": "HogQLQuery", "query": format!("{query} -- {n}")}})
                    .to_string(),
            ))
            .unwrap();
        let app = app.clone();
        tokio::spawn(async move {
            let response = app.oneshot(request).await.unwrap();
            let status = response.status();
            // A slow client.
            let mut bytes = 0;
            let mut body = response.into_body().into_data_stream();
            while let Some(part) = body.next().await {
                bytes += part.unwrap().len();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            (n % shapes.len(), status, bytes)
        })
    });
    let requests: Vec<_> = requests.collect();
    let watch = tokio::spawn(async move {
        let mut most = 0;
        loop {
            most = most.max(used());
            tokio::time::sleep(Duration::from_millis(5)).await;
            if requests.iter().all(tokio::task::JoinHandle::is_finished) {
                return (most, requests);
            }
        }
    });
    let (most, requests) = watch.await.unwrap();
    let mut seen = std::collections::BTreeMap::new();
    for request in requests {
        let (shape, status, bytes) = request.await.unwrap();
        *seen
            .entry((shape, status.as_u16(), bytes / 100_000))
            .or_insert(0) += 1;
        assert!(status != StatusCode::INTERNAL_SERVER_ERROR);
    }
    println!("shape, status, 100 KB: count {seen:?}");
    println!("{start} MB before, {most} MB at most, {} MB after", used());
    // In 36 runs it was 140 to 179 MB.
    assert!(most < 220, "{most} MB");
}
