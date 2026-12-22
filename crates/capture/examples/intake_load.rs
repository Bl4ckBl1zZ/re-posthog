//! Requests per second and memory of the SDK endpoints, over real HTTP.
//!
//! `cargo run --release -p app-capture --example intake_load [port] [seconds]`
//!
//! The server is a second process, so that its memory and CPU time are its own. It
//! stores in memory, and a consumer drops the records at once: no disk is measured.
#![allow(clippy::print_stdout, reason = "the result")]

use std::io::Write as _;
use std::net::SocketAddr;
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context as _, ensure};
use app_core::context::Context;
use app_core::log::{Consumer, DurableLog, Start, Stream};
use app_core::testing::{self, MemoryLog};
use axum::Router;
use bytes::Bytes;
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "serve") {
        return serve(args.get(1).context("port")?.parse()?).await;
    }
    let port: u16 = args.first().map_or(Ok(22510), |arg| arg.parse())?;
    let seconds: u64 = args.get(1).map_or(Ok(5), |arg| arg.parse())?;
    let server = Server::start(port)?;
    let result = measure(&server, port, Duration::from_secs(seconds)).await;
    drop(server);
    result
}

async fn serve(port: u16) -> anyhow::Result<()> {
    let log = MemoryLog::default();
    for stream in [Stream::Events, Stream::Replay] {
        log.register(stream, Consumer::Ingest, Start::Oldest)
            .await?;
        tokio::spawn(consume(log.clone(), stream));
    }
    let mut context = testing::context();
    context.log = Arc::new(log);
    let router: Router<Context> = app_capture::routes().into();
    let service = router
        .with_state(context)
        .into_make_service_with_connect_info::<SocketAddr>();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    axum::serve(listener, service).await?;
    Ok(())
}

async fn consume(log: MemoryLog, stream: Stream) -> anyhow::Result<()> {
    let mut next = 0;
    loop {
        log.wait_for(stream, next).await?;
        next = log.bounds(stream).await?.end;
        log.commit(stream, Consumer::Ingest, next).await?;
    }
}

/// Stopped when dropped.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Server {
    fn start(port: u16) -> anyhow::Result<Self> {
        let mut command = Command::new(std::env::current_exe()?);
        Ok(Self(command.args(["serve", &port.to_string()]).spawn()?))
    }

    fn proc(&self, file: &str) -> String {
        format!("/proc/{}/{file}", self.0.id())
    }

    /// A line of `/proc/pid/status`, in MiB.
    fn memory(&self, name: &str) -> anyhow::Result<u64> {
        let status = std::fs::read_to_string(self.proc("status"))?;
        let line = status.lines().find(|line| line.starts_with(name));
        let kib = line.and_then(|line| line.split_whitespace().nth(1));
        Ok(kib.context("no such line")?.parse::<u64>()? / 1024)
    }

    /// CPU time so far, in clock ticks of 10 ms.
    fn cpu(&self) -> anyhow::Result<u64> {
        let stat = std::fs::read_to_string(self.proc("stat"))?;
        let (_, fields) = stat.rsplit_once(')').context("stat")?;
        let fields: Vec<&str> = fields.split_whitespace().collect();
        Ok(fields[11].parse::<u64>()? + fields[12].parse::<u64>()?)
    }
}

struct Load {
    name: &'static str,
    path: &'static str,
    encoding: Option<&'static str>,
    body: Bytes,
    /// Events in a request.
    events: u64,
    /// Requests at the same time.
    parallel: usize,
    may_refuse: bool,
}

fn event(index: usize) -> serde_json::Value {
    json!({
        "event": "$pageview",
        "uuid": uuid::Uuid::now_v7(),
        "distinct_id": format!("user-{index}"),
        "timestamp": "2025-07-01T11:59:00.000Z",
        "properties": {
            "token": "phc_test", "distinct_id": format!("user-{index}"),
            "$current_url": format!("https://example.com/products/{index}?ref=home"),
            "$host": "example.com", "$pathname": format!("/products/{index}"),
            "$browser": "Chrome", "$browser_version": 126, "$os": "Windows",
            "$device_type": "Desktop", "$screen_height": 1080, "$screen_width": 1920,
            "$viewport_height": 937, "$viewport_width": 1920, "$lib": "web",
            "$lib_version": "1.255.1", "$insert_id": "k2j4h5g6f7d8s9a0",
            "$session_id": uuid::Uuid::now_v7(), "$window_id": uuid::Uuid::now_v7(),
            "$referrer": "https://www.google.com/", "$timezone": "Europe/Berlin",
            "title": "A product page", "price": 19.99, "tags": ["a", "b", "c"],
        },
    })
}

fn gzip(data: &[u8]) -> anyhow::Result<Bytes> {
    let level = flate2::Compression::default();
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), level);
    encoder.write_all(data)?;
    Ok(encoder.finish()?.into())
}

fn recording(bytes: usize) -> String {
    let mut text = String::new();
    let mut index: u64 = 1;
    while text.len() < bytes {
        // Not random, but not repeated either.
        index = index
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        text.push_str(&format!("<div class=\"c{index:x}\">text</div>"));
    }
    let data = json!([{"type": 2, "timestamp": 1_751_371_140_000_u64, "data": {"html": text}}]);
    json!({
        "event": "$snapshot", "distinct_id": "d", "token": "phc_test",
        "properties": {
            "$session_id": uuid::Uuid::now_v7(), "$window_id": "w", "$lib": "web",
            "$snapshot_bytes": bytes, "$snapshot_data": data,
        },
    })
    .to_string()
}

fn loads() -> anyhow::Result<Vec<Load>> {
    let events: Vec<_> = (0..100).map(event).collect();
    let v0 = json!({"token": "phc_test", "batch": events}).to_string();
    let v1 = json!({"created_at": "2025-07-01T11:59:30Z", "batch": events}).to_string();
    let load = |name, path, encoding, body, events, parallel| Load {
        name,
        path,
        encoding,
        body,
        events,
        parallel,
        may_refuse: false,
    };
    let v1_path = "/i/v1/analytics/events";
    let v1_zstd = zstd::encode_all(v1.as_bytes(), 3)?.into();
    let one = gzip(event(1).to_string().as_bytes())?;
    let recordings = gzip(recording(1 << 20).as_bytes())?;
    let large = gzip(recording(15 << 20).as_bytes())?;
    let tiny = vec![r#"{"event":"a","distinct_id":"d"}"#; 100_000].join(",");
    let tiny = format!(r#"{{"token":"phc_test","batch":[{tiny}]}}"#);
    let tiny = gzip(tiny.as_bytes())?;
    Ok(vec![
        load("/e, 1 event, gzip", "/e", None, one, 1, 64),
        load(
            "/batch, 100 events",
            "/batch",
            None,
            v0.clone().into(),
            100,
            64,
        ),
        load(
            "/batch, 100 events, gzip",
            "/batch",
            None,
            gzip(v0.as_bytes())?,
            100,
            64,
        ),
        load(
            "v1, 100 events, zstd",
            v1_path,
            Some("zstd"),
            v1_zstd,
            100,
            64,
        ),
        load("/s, 1 MiB, gzip", "/s", None, recordings, 1, 64),
        Load {
            may_refuse: true,
            ..load(
                "/batch, 100,000 tiny events",
                "/batch",
                None,
                tiny,
                100_000,
                32,
            )
        },
        Load {
            may_refuse: true,
            ..load("/s, 15 MiB, gzip, overload", "/s", None, large, 1, 200)
        },
    ])
}

async fn measure(server: &Server, port: u16, time: Duration) -> anyhow::Result<()> {
    let client = reqwest::Client::builder().no_proxy().build()?;
    let base = format!("http://127.0.0.1:{port}");
    let started = Instant::now();
    while client.get(format!("{base}/none")).send().await.is_err() {
        ensure!(started.elapsed() < Duration::from_secs(10), "no server");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    println!("server at rest: {} MiB", server.memory("VmRSS")?);
    println!(
        "{:<28}{:>8}{:>10}{:>10}{:>7}{:>8}{:>8}{:>7}{:>7}{:>6}",
        "", "body", "req/s", "events/s", "503", "p50 ms", "p99 ms", "cores", "peak", "after"
    );
    for load in loads()? {
        run(server, &client, &base, load, time).await?;
    }
    Ok(())
}

async fn run(
    server: &Server,
    client: &reqwest::Client,
    base: &str,
    load: Load,
    time: Duration,
) -> anyhow::Result<()> {
    // Starts a new peak.
    std::fs::write(server.proc("clear_refs"), "5")?;
    let refused = Arc::new(AtomicU64::new(0));
    let (cpu, started) = (server.cpu()?, Instant::now());
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..load.parallel {
        let mut request = client
            .post(format!("{base}{}", load.path))
            .header("content-type", "application/json")
            .body(load.body.clone());
        if load.path.starts_with("/i/v1") {
            request = request
                .bearer_auth("phc_test")
                .header("user-agent", "load/1")
                .header("posthog-sdk-info", "posthog-node/6.13.3")
                .header("posthog-attempt", "1")
                .header("posthog-request-id", uuid::Uuid::now_v7().to_string())
                .header("posthog-request-timestamp", "2025-07-01T12:00:00Z");
        }
        if let Some(encoding) = load.encoding {
            request = request.header("content-encoding", encoding);
        }
        let refused = Arc::clone(&refused);
        tasks.spawn(async move {
            let mut times = Vec::new();
            while started.elapsed() < time {
                let sent = Instant::now();
                let response = request.try_clone().context("clone")?.send().await?;
                let status = response.status().as_u16();
                let answer = response.bytes().await?;
                match status {
                    200 => times.push(sent.elapsed()),
                    503 if load.may_refuse => {
                        refused.fetch_add(1, Ordering::Relaxed);
                    }
                    _ => anyhow::bail!("{status} {}", String::from_utf8_lossy(&answer)),
                }
            }
            Ok(times)
        });
    }
    let mut times = Vec::new();
    while let Some(result) = tasks.join_next().await {
        times.extend(result??);
    }
    let elapsed = started.elapsed().as_secs_f64();
    let cores = (server.cpu()? - cpu) as f64 / 100.0 / elapsed;
    let peak = server.memory("VmHWM")?;
    tokio::time::sleep(Duration::from_secs(1)).await;
    times.sort_unstable();
    let at = |part: usize| {
        let time = times.get(times.len() * part / 100);
        time.map_or(0.0, |time| time.as_secs_f64() * 1000.0)
    };
    let rate = times.len() as f64 / elapsed;
    println!(
        "{:<28}{:>8}{:>10.0}{:>10.0}{:>7}{:>8.1}{:>8.1}{:>7.1}{:>7}{:>6}",
        load.name,
        load.body.len(),
        rate,
        rate * load.events as f64,
        refused.load(Ordering::Relaxed),
        at(50),
        at(99),
        cores,
        peak,
        server.memory("VmRSS")?,
    );
    Ok(())
}
