//! Time and memory of the whole server with many recordings, over real HTTP.
//!
//! `cargo run --release -p app-api --example recordings_load [recordings]`
//!
//! Needs the databases of the lane. The server is a second process, so that its memory
//! and CPU time are its own. Everything is synthetic.
#![allow(clippy::print_stdout, clippy::unwrap_used, reason = "a measurement")]

use std::io::Write as _;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use app_core::clickhouse::ClickHouse;
use app_core::config::Config;
use bytes::Bytes;
use futures::StreamExt as _;
use reqwest::Client;
use serde_json::{Value, json};
use uuid::Uuid;

#[cfg(not(target_env = "msvc"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

const UPLOADS: usize = 6;
const PARALLEL: usize = 32;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [serve, address, data] = &args[..]
        && serve == "serve"
    {
        let config = Config::read(|name| match name {
            "PUBLIC_URL" => Some(format!("http://{address}")),
            "DATA_DIR" | "LOG_NAME" => Some(data.clone()),
            "SECRET_KEY" => Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
            "SIGNUP_ENABLED" => Some("true".into()),
            _ => std::env::var(name).ok(),
        })?;
        let listener = tokio::net::TcpListener::bind(address).await?;
        let stop = tokio_util::sync::CancellationToken::new();
        return app_api::server::run(config, listener, stop).await;
    }
    let count = args.first().map_or(Ok(10_000), |arg| arg.parse())?;
    measure(count).await;
    Ok(())
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Server {
    /// MiB.
    fn memory(&self, name: &str) -> u64 {
        let status = std::fs::read_to_string(format!("/proc/{}/status", self.0.id())).unwrap();
        let line = status.lines().find(|line| line.starts_with(name)).unwrap();
        line.split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u64>()
            .unwrap()
            / 1024
    }

    /// The highest memory from now on.
    fn reset_peak(&self) {
        std::fs::write(format!("/proc/{}/clear_refs", self.0.id()), "5").unwrap();
    }

    /// Seconds.
    fn cpu(&self) -> f64 {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", self.0.id())).unwrap();
        let fields: Vec<&str> = stat
            .rsplit_once(')')
            .unwrap()
            .1
            .split_whitespace()
            .collect();
        (fields[11].parse::<f64>().unwrap() + fields[12].parse::<f64>().unwrap()) / 100.0
    }

    fn report(&self, what: &str, cpu: f64) {
        println!(
            "{what}: {:.1} s of CPU, {} MiB now, {} MiB at most",
            self.cpu() - cpu,
            self.memory("VmRSS"),
            self.memory("VmHWM")
        );
    }
}

fn mix(n: u64) -> u64 {
    let n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    n ^ (n >> 31)
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut gzip = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    gzip.write_all(data).unwrap();
    gzip.finish().unwrap()
}

/// As the SDK does it: gzip, one character per byte.
fn pack(value: &Value) -> Value {
    let bytes = gzip(value.to_string().as_bytes()).into_iter();
    bytes.map(char::from).collect::<String>().into()
}

fn node(seed: u64, id: u64) -> Value {
    let words = ["price", "order", "Settings", "customer", "total", "open"];
    let word = |n: u64| words[(mix(seed + n) % 6) as usize];
    json!({"type": 2, "tagName": "div", "id": id, "attributes": {
        "class": format!("flex items-{} p-{}", word(1), mix(seed) % 9)}, "childNodes": [
        {"type": 3, "id": id + 1, "textContent": format!("{} {}", word(4), mix(seed + 6) % 100_000)}]})
}

/// One of the uploads of a recording of a minute: the first has the page.
fn upload(token: &str, session: Uuid, seed: u64, part: usize, start: i64) -> Bytes {
    let time = start + part as i64 * 10_000;
    let mut items = vec![];
    if part == 0 {
        items.push(
            json!({"type": 4, "timestamp": time, "data": {"width": 1400, "height": 900,
            "href": format!("https://app.example.com/orders/{}", seed % 100)}}),
        );
        let nodes: Vec<_> = (0..600).map(|n| node(seed * 7 + n, n * 2 + 10)).collect();
        let data = json!({"node": {"type": 0, "id": 1, "childNodes": nodes},
            "initialOffset": {"top": 0, "left": 0}});
        items.push(json!({"type": 2, "timestamp": time, "cv": "2024-10", "data": pack(&data)}));
    }
    for tick in 0..10 {
        let time = time + tick * 1000;
        let random = |n: u64| mix(seed * 1_000_003 + (part as u64 * 10 + tick as u64) * 101 + n);
        let positions: Vec<_> = (0..10)
            .map(|n| {
                json!({"x": random(n) % 1400, "y": random(n + 20) % 900,
                "id": random(n + 40) % 1200, "timeOffset": n as i64 * 50 - 500})
            })
            .collect();
        items.push(
            json!({"type": 3, "timestamp": time, "data": {"source": 1, "positions": positions}}),
        );
        items.push(
            json!({"type": 3, "timestamp": time + 1, "data": {"source": 2, "type": 2, "id": 11}}),
        );
        items.push(json!({"type": 6, "timestamp": time + 2, "data": {"plugin": "rrweb/console@1",
            "payload": {"level": if random(60) % 50 == 0 { "error" } else { "log" },
            "payload": [format!("\"request {} took {} ms\"", random(61) % 10_000, random(62) % 900)]}}}));
    }
    let body = json!([{"event": "$snapshot", "properties": {"token": token,
        "distinct_id": format!("user-{}", seed % 2000), "$session_id": session,
        "$window_id": session, "$snapshot_source": "web", "$lib": "web", "$snapshot_data": items}}]);
    gzip(body.to_string().as_bytes()).into()
}

fn times(name: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at =
        |part: usize| times[(times.len() * part / 100).min(times.len() - 1)].as_secs_f64() * 1000.0;
    println!(
        "  {name}: {:.1} ms, p95 {:.1}, max {:.1}",
        at(50),
        at(95),
        at(100)
    );
}

struct Api {
    http: Client,
    url: String,
    cookie: String,
    team: i64,
}

impl Api {
    async fn get(&self, path: &str) -> Bytes {
        let url = format!(
            "{}/api/projects/{}/session_recordings{path}",
            self.url, self.team
        );
        let request = self.http.get(url).header("cookie", &self.cookie);
        // As browsers do.
        let request = request.header("accept-encoding", "gzip, deflate, br, zstd");
        let answer = request.send().await.unwrap();
        let status = answer.status();
        let body = answer.bytes().await.unwrap();
        assert!(status.is_success(), "{path}: {status} {body:?}");
        body
    }

    async fn time(&self, server: &Server, name: &str, paths: &[String], parallel: usize) {
        server.reset_peak();
        let size = std::sync::atomic::AtomicUsize::new(0);
        let all = futures::stream::iter(paths).map(async |path| {
            let begun = Instant::now();
            let body = self.get(path).await;
            size.fetch_add(body.len(), std::sync::atomic::Ordering::Relaxed);
            begun.elapsed()
        });
        let all: Vec<_> = all.buffer_unordered(parallel).collect().await;
        let size = size.into_inner() / paths.len();
        let peak = server.memory("VmHWM");
        times(
            &format!("{name} x{parallel}, {size} bytes, {peak} MiB at most"),
            all,
        );
    }
}

async fn until(what: &str, mut check: impl AsyncFnMut() -> bool) {
    for _ in 0..1200 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what} did not happen")
}

async fn measure(count: usize) {
    let data = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = port.local_addr().unwrap().to_string();
    drop(port);
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["serve", &address]).arg(data.path());
    let server = Server(command.spawn().unwrap());
    let url = format!("http://{address}");
    let http = Client::new();
    until("ready", async || {
        let answer = http.get(format!("{url}/_ready")).send().await;
        answer.is_ok_and(|answer| answer.status().is_success())
    })
    .await;
    let person = Uuid::new_v4().simple();
    let signup = http
        .post(format!("{url}/api/signup/"))
        .header("origin", &url);
    let answer = signup
        .json(&json!({"email": format!("{person}@example.com"),
            "password": "correct horse battery staple 42", "organization_name": "Test"}))
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 201);
    let cookies = answer.headers().get_all("set-cookie").iter();
    let cookies: Vec<_> = cookies
        .map(|cookie| {
            cookie
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    let cookie = cookies.join("; ");
    let project = http
        .get(format!("{url}/api/projects/"))
        .header("cookie", &cookie);
    let project: Value = project.send().await.unwrap().json().await.unwrap();
    let project = &project["results"][0];
    let team = project["id"].as_i64().unwrap();
    let token = project["api_token"].as_str().unwrap();
    let settings = http.patch(format!("{url}/api/environments/{team}/"));
    let settings = settings.header("cookie", &cookie).header("origin", &url);
    let settings = settings
        .json(&json!({"session_recording_opt_in": true,
            "settings": {"capture_console_log_opt_in": true}}))
        .send()
        .await
        .unwrap();
    assert!(
        settings.status().is_success(),
        "{}",
        settings.text().await.unwrap()
    );
    let api = Api {
        http: http.clone(),
        url: url.clone(),
        cookie,
        team,
    };
    println!("idle: {} MiB", server.memory("VmRSS"));
    let before = tables().await;

    // As in real life, many recordings are going on at the same time.
    let ids: Vec<Uuid> = (0..count).map(|_| Uuid::now_v7()).collect();
    let now = chrono::Utc::now().timestamp_millis();
    let start = |n: usize| now - 60_000 - (mix(n as u64) % (48 * 3_600_000)) as i64;
    server.reset_peak();
    let (cpu, begun) = (server.cpu(), Instant::now());
    let sent = std::sync::atomic::AtomicUsize::new(0);
    let group = 500;
    let order = (0..count.div_ceil(group)).flat_map(|first| {
        let recordings = first * group..((first + 1) * group).min(count);
        (0..UPLOADS).flat_map(move |part| recordings.clone().map(move |n| (n, part)))
    });
    let sending = futures::stream::iter(order).map(|(n, part)| {
        let (session, start) = (ids[n], start(n));
        let (token, http, url) = (
            token.to_owned(),
            http.clone(),
            format!("{url}/s/?compression=gzip-js"),
        );
        let sent = &sent;
        async move {
            let body =
                tokio::task::spawn_blocking(move || upload(&token, session, n as u64, part, start));
            let body = body.await.unwrap();
            sent.fetch_add(body.len(), std::sync::atomic::Ordering::Relaxed);
            let begun = Instant::now();
            let answer = http
                .post(url)
                .header("content-type", "text/plain")
                .body(body);
            let answer = answer.send().await.unwrap();
            assert_eq!(answer.status(), 200);
            begun.elapsed()
        }
    });
    let taken: Vec<_> = sending.buffer_unordered(PARALLEL).collect().await;
    let seconds = begun.elapsed().as_secs_f64();
    println!(
        "{} uploads in {seconds:.1} s: {:.0} a second, {:.1} MB",
        taken.len(),
        taken.len() as f64 / seconds,
        sent.into_inner() as f64 / 1e6
    );
    times("answer", taken);
    server.report("sending", cpu);
    let last: Vec<String> = ids[count.saturating_sub(50)..]
        .iter()
        .map(Uuid::to_string)
        .collect();
    until("storing", async || {
        let mut stored = 0;
        for id in &last {
            let url = format!("{url}/api/projects/{team}/session_recordings/{id}");
            let answer = http
                .get(url)
                .header("cookie", &api.cookie)
                .send()
                .await
                .unwrap();
            if !answer.status().is_success() {
                return false;
            }
            stored += answer.json::<Value>().await.unwrap()["block_count"]
                .as_u64()
                .unwrap();
        }
        stored == (last.len() * UPLOADS) as u64
    })
    .await;
    println!("all stored after {:.1} s", begun.elapsed().as_secs_f64());
    server.report("storing", cpu);
    let files = walk(&data.path().join("blobs"));
    println!(
        "{} files, {:.1} MB in DATA_DIR/blobs",
        files.0,
        files.1 as f64 / 1e6
    );
    tokio::time::sleep(Duration::from_secs(5)).await;
    println!("5 s later: {} MiB", server.memory("VmRSS"));
    for (name, size) in tables().await {
        let added = size - before.get(&name).copied().unwrap_or(0);
        println!("{:.2} MB more in {name}", added as f64 / 1e6);
    }

    let lists = [
        ("list", ""),
        ("list 100", "?limit=100"),
        ("list by errors", "?order=console_error_count"),
        ("list by duration", "?order=duration&duration_min=5"),
        ("list with a console text", "?console_text=request%2077"),
        ("list with an address", "?url=orders%2F7"),
        ("list of a user", "?distinct_id=user-7"),
    ];
    for (name, path) in lists {
        for parallel in [1, 16] {
            let paths = vec![path.to_owned(); if parallel == 1 { 20 } else { 100 }];
            api.time(&server, name, &paths, parallel).await;
        }
    }
    for part in [
        "",
        "/blocks",
        "/snapshots",
        "/console",
        "/console?search=77",
        "/events",
        "/sharing",
    ] {
        for parallel in [1, 16] {
            let some = ids.iter().step_by((count / 300).max(1));
            let paths: Vec<_> = some.map(|id| format!("/{id}{part}")).collect();
            api.time(&server, &format!("one{part}"), &paths, parallel)
                .await;
        }
    }

    long_recording(&api, &server, token).await;
    let cpu = server.cpu();
    tokio::time::sleep(Duration::from_secs(10)).await;
    server.report("10 s of rest", cpu);
}

/// Three hours in 1,080 uploads.
async fn long_recording(api: &Api, server: &Server, token: &str) {
    let session = Uuid::now_v7();
    let start = chrono::Utc::now().timestamp_millis() - 3 * 3_600_000;
    let uploads = 1080;
    for part in 0..uploads {
        let body = upload(
            token,
            session,
            1_000_000 + part as u64,
            0,
            start + part as i64 * 10_000,
        );
        let url = format!("{}/s/?compression=gzip-js", api.url);
        let answer = api
            .http
            .post(url)
            .header("content-type", "text/plain")
            .body(body);
        assert_eq!(answer.send().await.unwrap().status(), 200);
    }
    until("storing the long one", async || {
        let url = format!(
            "{}/api/projects/{}/session_recordings/{session}",
            api.url, api.team
        );
        let answer = api
            .http
            .get(url)
            .header("cookie", &api.cookie)
            .send()
            .await
            .unwrap();
        answer.status().is_success()
            && answer.json::<Value>().await.unwrap()["block_count"] == uploads
    })
    .await;
    println!("a long recording:");
    for part in ["/blocks", "/snapshots", "/console"] {
        for parallel in [1, 8] {
            let paths = vec![format!("/{session}{part}"); 2 * parallel + 8];
            api.time(server, part, &paths, parallel).await;
        }
    }
}

/// Bytes of each ClickHouse table about recordings.
async fn tables() -> std::collections::BTreeMap<String, i64> {
    #[derive(serde::Deserialize)]
    struct Row {
        name: String,
        size: i64,
    }
    let config = Config::read(|name| match name {
        "PUBLIC_URL" => Some("http://127.0.0.1".into()),
        "DATA_DIR" => Some("unused".into()),
        "SECRET_KEY" => Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
        _ => std::env::var(name).ok(),
    });
    let clickhouse = ClickHouse::new(config.unwrap().clickhouse).unwrap();
    let rows = clickhouse
        .statement(
            "SELECT table AS name, toInt64(sum(bytes_on_disk)) AS size FROM system.parts \
             WHERE active AND database = currentDatabase() \
             AND (table LIKE '%replay%' OR table LIKE '%recording%') GROUP BY table",
        )
        .setting("output_format_json_quote_64bit_integers", 0);
    let rows: Vec<Row> = rows.rows().await.unwrap();
    rows.into_iter().map(|row| (row.name, row.size)).collect()
}

/// Number and size of the files.
fn walk(directory: &std::path::Path) -> (usize, u64) {
    let mut all = (0, 0);
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let metadata = entry.metadata().unwrap();
        let (count, size) = if metadata.is_dir() {
            walk(&entry.path())
        } else {
            (1, metadata.len())
        };
        all = (all.0 + count, all.1 + size);
    }
    all
}
