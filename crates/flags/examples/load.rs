//! Measures `/flags` with 50 flags on 2 server threads:
//! `cargo run --release -p app-flags --example load`. Needs the lane's Postgres.

#![allow(clippy::unwrap_used, reason = "only for measuring")]

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::teams::Team;
use app_core::testing;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const FLAGS: usize = 50;
const PERSONS: usize = 1000;
const CONNECTIONS: usize = 32;
const DURATION: Duration = Duration::from_secs(10);

fn runtime(threads: usize) -> tokio::runtime::Runtime {
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    builder
        .worker_threads(threads)
        .enable_all()
        .build()
        .unwrap()
}

/// A mix as in a real project: rollouts, properties, a regex and variants.
fn filters(index: usize) -> Value {
    let property = |key: &str, operator: &str, value: Value| json!({"key": key, "type": "person", "operator": operator, "value": value});
    let properties = match index % 5 {
        0 => json!([]),
        1 => json!([property("plan", "exact", json!(["pro", "team"]))]),
        2 => json!([property("email", "icontains", json!("@example.com"))]),
        3 => json!([property(
            "email",
            "regex",
            json!("^[a-z0-9]+@(example|test)\\.com$")
        )]),
        _ => json!([
            property("age", "gt", json!(30)),
            property("plan", "is_set", json!("is_set"))
        ]),
    };
    let half = json!({"properties": [], "rollout_percentage": 50});
    json!({
        "groups": [{"properties": properties, "rollout_percentage": 80}, half],
        "multivariate": (index.is_multiple_of(4)).then(|| json!({"variants": [
            {"key": "control", "rollout_percentage": 50}, {"key": "test", "rollout_percentage": 50}]})),
        "payloads": {},
    })
}

async fn prepare() -> (Context, Team) {
    let context = testing::context();
    testing::seed(&context).await;
    let team = testing::new_team(&context).await;
    for index in 0..FLAGS {
        sqlx::query("INSERT INTO feature_flags (team_id, key, filters) VALUES ($1, $2, $3)")
            .bind(team.id)
            .bind(format!("flag-{index}"))
            .bind(filters(index))
            .execute(&context.postgres)
            .await
            .unwrap();
    }
    sqlx::query(
        "WITH p AS (INSERT INTO persons (team_id, uuid, properties, created_at) \
           SELECT $1, gen_random_uuid(), jsonb_build_object('plan', 'pro', 'age', n % 60, \
             'email', 'user' || n || '@example.com', 'n', n), now() \
           FROM generate_series(1, $2::int) n RETURNING id, properties) \
         INSERT INTO person_distinct_ids (team_id, distinct_id, person_id) \
         SELECT $1, 'user' || (properties ->> 'n'), id FROM p",
    )
    .bind(team.id)
    .bind(PERSONS as i32)
    .execute(&context.postgres)
    .await
    .unwrap();
    (testing::context_with(vec![team.clone()]), team)
}

/// Sends requests one after another and returns the time of each.
async fn client(address: SocketAddr, number: usize, token: String, stored: bool) -> Vec<Duration> {
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream.set_nodelay(true).unwrap();
    let mut times = Vec::new();
    let mut buffer = vec![0; 64 * 1024];
    let start = Instant::now();
    while start.elapsed() < DURATION {
        let id = format!("user{}", (number * 131 + times.len()) % PERSONS + 1);
        let mut body = json!({"token": token, "distinct_id": id, "geoip_disable": true});
        if !stored {
            body["person_properties"] =
                json!({"plan": "pro", "email": "a1@example.com", "age": times.len() % 60});
        }
        let body = body.to_string();
        let request = format!(
            "POST /flags/?v=2 HTTP/1.1\r\nhost: x\r\ncontent-type: application/json\r\n\
             content-length: {}\r\n\r\n{body}",
            body.len()
        );
        let sent = Instant::now();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut read = 0;
        loop {
            read += stream.read(&mut buffer[read..]).await.unwrap();
            let text = &buffer[..read];
            let Some(head) = text.windows(4).position(|window| window == b"\r\n\r\n") else {
                continue;
            };
            let headers = std::str::from_utf8(&text[..head]).unwrap();
            assert!(headers.starts_with("HTTP/1.1 200"), "{headers}");
            let length = headers.split("content-length: ").nth(1).unwrap();
            let length: usize = length.split("\r\n").next().unwrap().parse().unwrap();
            if read >= head + 4 + length {
                assert!(
                    !text
                        .windows(33)
                        .any(|w| w == b"\"errorsWhileComputingFlags\":true,\"")
                );
                break;
            }
        }
        times.push(sent.elapsed());
    }
    times
}

fn memory(name: &str) -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find(|line| line.starts_with(name));
    line.unwrap_or("unknown")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn main() {
    patterns();
    if std::env::args().any(|argument| argument == "patterns") {
        return;
    }
    let server = runtime(2);
    let clients = runtime(2);
    let (context, team) = server.block_on(prepare());
    println!("before: {}", memory("VmRSS"));
    let router = app_flags::routes().split_for_parts().0.with_state(context);
    let listener = server
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let address = listener.local_addr().unwrap();
    server.spawn(async move { axum::serve(listener, router).await });
    for (name, stored) in [
        ("properties in the request", false),
        ("person from Postgres", true),
    ] {
        let load = |number| clients.spawn(client(address, number, team.api_token.clone(), stored));
        let load: Vec<_> = (0..CONNECTIONS).map(load).collect();
        let times = clients.block_on(futures::future::join_all(load));
        let mut times: Vec<_> = times.into_iter().flat_map(Result::unwrap).collect();
        times.sort();
        let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize];
        println!(
            "{name}: {:.0} requests/s, p50 {:?}, p99 {:?}, max {:?}, {}, {}",
            times.len() as f64 / DURATION.as_secs_f64(),
            at(0.5),
            at(0.99),
            at(1.0),
            memory("VmRSS"),
            memory("VmHWM"),
        );
    }
}

/// What the worst patterns cost: to compile, and to run on a text of 16 KB.
fn patterns() {
    use app_flags::matching::{Patterns, PropertyFilter, Settings, pattern_size};
    use serde::Deserialize;
    let settings = Settings {
        timezone: chrono_tz::UTC,
        now: chrono::Utc::now(),
        explicit_exact: false,
        null_counts_as_not_set: false,
    };
    for pattern in [
        "^x$",
        ".com",
        "^[a-z0-9.]+@example\\.(com|org)$",
        "^\\w+@example\\.com$",
        "(?i)firefox|chrome|safari",
        "^[\\w.-]{1,64}@[\\w-]+\\.com$",
        "\\w{20}",
        "\\w{50}",
        "\\w{250}",
    ] {
        let start = Instant::now();
        let size = pattern_size(pattern, usize::MAX);
        println!("{pattern}: {size:?} bytes in {:?}", start.elapsed());
    }
    let before = memory("VmRSS");
    let start = Instant::now();
    let mut patterns = Patterns::new(usize::MAX);
    let filters: Vec<_> = (0..20)
        .map(|index| {
            let value = format!("\\w{{20}}{index}");
            let filter = json!({"key": "a", "type": "person", "operator": "regex", "value": value});
            let filter = PropertyFilter::deserialize(&filter).unwrap();
            filter.prepare(&mut patterns, usize::MAX).unwrap();
            filter
        })
        .collect();
    let (time, after) = (start.elapsed(), memory("VmRSS"));
    println!(
        "{} large patterns: {time:?}, {before} to {after}",
        filters.len()
    );
    let text = "a".repeat(16 * 1024 - 1) + "!";
    for pattern in ["(?=(a+)+$)a", "(?<!b)(a+)+$", "(a*)*\\1$", "(?<=(a|aa)+)b"] {
        let filter = json!({"key": "a", "type": "person", "operator": "regex", "value": pattern});
        let filter = PropertyFilter::deserialize(&filter).unwrap();
        let properties = [("a".to_owned(), Value::from(text.clone()))];
        let start = Instant::now();
        let result = filter.matches(&properties.into_iter().collect(), &settings);
        println!("{pattern}: {result:?} in {:?}", start.elapsed());
    }
}
