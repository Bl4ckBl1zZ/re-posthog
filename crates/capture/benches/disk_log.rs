//! Throughput, latency and memory of the log. Needs no nightly compiler, so it is a
//! test that only runs when asked for:
//!
//!     cargo test --release -p app-capture --bench disk_log -- --nocapture
//!
//! `DISK_LOG_BENCH_DIR` chooses the disk. Use `taskset -c 0,1` for 2 CPUs.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use app_capture::disk_log::{Config, DiskLog};
use app_core::log::{Consumer, DurableLog, Start, Stream};
use bytes::Bytes;

const RUN: Duration = Duration::from_secs(4);

fn status(field: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with(field)).unwrap();
    let kb = line.split_whitespace().nth(1).unwrap();
    kb.parse::<u64>().unwrap() / 1024
}

/// CPU time of this process.
fn cpu() -> Duration {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let fields = stat.rsplit(')').next().unwrap().split_whitespace();
    let ticks: Vec<u64> = fields
        .skip(11)
        .take(2)
        .map(|n| n.parse().unwrap())
        .collect();
    Duration::from_millis((ticks[0] + ticks[1]) * 10)
}

fn record() -> Vec<Bytes> {
    vec![Bytes::from(vec![7; 1024])]
}

fn report(name: &str, took: Duration, cpu: Duration, mut latencies: Vec<Duration>) {
    latencies.sort_unstable();
    let count = latencies.len();
    let at = |part: f64| latencies[((count - 1) as f64 * part) as usize];
    println!(
        "{name:>18}: {:>7.0} records/s  p50 {:>8.2?}  p99 {:>8.2?}  max {:>8.2?}  cpu {:>4.0}%  rss {} MB, peak {} MB",
        count as f64 / took.as_secs_f64(),
        at(0.5),
        at(0.99),
        at(1.0),
        100.0 * cpu.as_secs_f64() / took.as_secs_f64(),
        status("VmRSS"),
        status("VmHWM"),
    );
}

async fn callers(log: &Arc<DiskLog>, callers: usize) {
    let (start, before, syncs) = (Instant::now(), cpu(), syncs(log));
    let tasks = (0..callers).map(|_| {
        let log = Arc::clone(log);
        tokio::spawn(async move {
            let mut latencies = Vec::new();
            while start.elapsed() < RUN {
                let begin = Instant::now();
                log.append(Stream::Events, record()).await.unwrap();
                latencies.push(begin.elapsed());
            }
            latencies
        })
    });
    let latencies = futures::future::join_all(tasks).await;
    let latencies: Vec<_> = latencies.into_iter().flat_map(Result::unwrap).collect();
    let name = format!("{callers} callers");
    report(&name, start.elapsed(), cpu() - before, latencies);
    println!("{:>20}{} syncs", "", self::syncs(log) - syncs);
}

fn syncs(log: &DiskLog) -> u64 {
    log.metrics().streams[0].fsync.count
}

/// Independent requests at a fixed rate, whatever the latency is.
async fn paced(log: &Arc<DiskLog>, rate: u64) {
    let (start, before) = (Instant::now(), cpu());
    let count = rate * RUN.as_secs();
    let mut tasks = Vec::new();
    for n in 0..count {
        let due = start + Duration::from_micros(n * 1_000_000 / rate);
        tokio::time::sleep_until(due.into()).await;
        let log = Arc::clone(log);
        tasks.push(tokio::spawn(async move {
            let begin = Instant::now();
            log.append(Stream::Events, record()).await.unwrap();
            begin.elapsed()
        }));
    }
    let latencies = futures::future::join_all(tasks).await;
    let latencies = latencies.into_iter().map(Result::unwrap).collect();
    let name = format!("{rate} requests/s");
    report(&name, start.elapsed(), cpu() - before, latencies);
}

#[test]
fn throughput_and_latency() {
    let base = std::env::var("DISK_LOG_BENCH_DIR").unwrap_or_else(|_| ".".into());
    let dir = tempfile::tempdir_in(base).unwrap();
    let mut runtime = tokio::runtime::Builder::new_multi_thread();
    let runtime = runtime.worker_threads(2).enable_all().build().unwrap();
    runtime.block_on(async {
        let config = Config::new(dir.path(), 20 << 30);
        println!("rss before opening: {} MB", status("VmRSS"));
        let log = Arc::new(DiskLog::open(config.clone()).await.unwrap());
        println!("rss after opening: {} MB", status("VmRSS"));
        for n in [1, 32, 256] {
            callers(&log, n).await;
        }
        paced(&log, 500).await;

        let end = log.bounds(Stream::Events).await.unwrap().end;
        let (stream, consumer) = (Stream::Events, Consumer::Ingest);
        log.register(stream, consumer, Start::Oldest).await.unwrap();
        let (start, mut next) = (Instant::now(), 0);
        while next < end {
            next = log.read(stream, next, None, 4 << 20).await.unwrap().next;
        }
        let rate = end as f64 / start.elapsed().as_secs_f64();
        println!(
            "read {end} records: {rate:.0} records/s, rss {} MB",
            status("VmRSS")
        );
        let start = Instant::now();
        for n in 1..=100 {
            log.commit(stream, consumer, n).await.unwrap();
        }
        println!("commit: {:.2?} on average", start.elapsed() / 100);
        println!("{:?}", log.metrics().streams[0].fsync);
        drop(log);
        let start = Instant::now();
        drop(DiskLog::open(config).await.unwrap());
        println!("open and close again: {:.2?}", start.elapsed());
    });
}
