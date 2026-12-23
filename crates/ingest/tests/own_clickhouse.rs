//! Tests and measurements that need a ClickHouse of their own. They use Docker, so they
//! run only when asked for:
//! `cargo nextest run -p app-ingest --release --run-ignored only --test own_clickhouse`
#![allow(clippy::unwrap_used)]

mod support;

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::clickhouse::ClickHouse;
use app_core::event::LogRecord;
use app_core::log::{
    Batch, Consumer, DurableLog, Entry, LogError, Offset, Position, RECORD_OVERHEAD, Record, Start,
    Stream,
};
use app_ingest::Options;
use async_trait::async_trait;
use bytes::Bytes;
use serde_json::{Value, json};
use support::server::Server;
use support::{World, append, drain, drain_within, event, fast, world};
use tokio::sync::{Mutex, Notify};

fn with(world: &World, clickhouse: ClickHouse) -> app_core::context::Context {
    let mut context = world.context.clone();
    context.clickhouse_read = clickhouse.clone();
    context.clickhouse = clickhouse;
    context
}

async fn number(clickhouse: &ClickHouse, sql: &str) -> f64 {
    let answer = clickhouse.statement(sql).execute().await.unwrap();
    String::from_utf8_lossy(&answer).trim().parse().unwrap()
}

/// Each batch has events of 30 months, so a kill leaves some of them stored.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs Docker"]
async fn clickhouse_is_killed_again_and_again() {
    const EVENTS: u32 = 6000;
    let server = Server::start(22610, "2g", "2").await;
    let world = world(|_| {}).await;
    let context = with(&world, server.database("killed").await);
    let events: Vec<_> = (0..EVENTS)
        .map(|n| {
            let mut event = event(
                &world.team,
                "e",
                &format!("p{}", n % 50),
                n,
                &json!({"n": n}),
            );
            event.timestamp -= chrono::Duration::days(i64::from(n % 30) * 30);
            event
        })
        .collect();
    append(&*context.log, &events).await;
    let options = Options {
        batch_events: 100,
        ..fast()
    };
    let mut kills = 0;
    {
        let mut work = std::pin::pin!(async {
            let mut consumer = app_ingest::Consumer::open(context.clone(), options).await;
            while !support::is_drained(&*context.log).await {
                consumer.step().await;
            }
        });
        loop {
            let time = Duration::from_millis(rand::random_range(20..700));
            if tokio::time::timeout(time, &mut work).await.is_ok() {
                break;
            }
            if kills < 8 {
                server.kill();
                kills += 1;
                server.start_again();
            }
        }
    }
    server.wait().await;
    let rows = support::stored(&context, &world.team).await;
    let unique: HashSet<_> = rows.iter().map(|row| row.uuid).collect();
    println!(
        "killed {kills} times, {} rows, {} events",
        rows.len(),
        unique.len()
    );
    assert_eq!(
        (rows.len(), unique.len()),
        (EVENTS as usize, EVENTS as usize)
    );
    assert!(kills >= 5);
}

/// A log that makes its records when they are read, so that they use no memory.
struct Generated {
    /// Records that differ only in the uuid.
    templates: Vec<Vec<u8>>,
    end: std::sync::atomic::AtomicU64,
    more: Notify,
    position: Mutex<Position>,
}

impl Generated {
    fn new(world: &World) -> Self {
        let words = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu".split(' ');
        let words: Vec<_> = words.collect();
        let templates = (0..2000_u32).map(|n| {
            let pick = |by: u32| words[(n / by) as usize % words.len()];
            let page = format!("https://www.example.com/{}/{}?ref={n}", pick(1), pick(12));
            let mut properties = json!({
                "$browser": "Chrome", "$browser_version": 140, "$os": "Mac OS X", "$os_version": "10.15.7",
                "$device_type": "Desktop", "$current_url": page, "$host": "www.example.com",
                "$pathname": format!("/{}/{}", pick(1), pick(12)), "$screen_height": 1117,
                "$screen_width": 1728, "$viewport_height": 958, "$viewport_width": 1728,
                "$lib": "web", "$lib_version": "1.467.5", "$referrer": "$direct",
                "$referring_domain": "$direct", "$insert_id": format!("{n:016x}"),
                "$time": 1_750_000_000.123, "distinct_id": format!("user-{}", n % 500),
                "$device_id": format!("0197c5a0-0000-7000-8000-{n:012}"),
                "$session_id": format!("0197c5a0-0000-7000-9000-{:012}", n % 500),
                "$window_id": format!("0197c5a0-0000-7000-a000-{:012}", n % 500),
                "title": format!("{} {} {}", pick(3), pick(5), pick(7)), "$is_identified": true,
            });
            // Most web traffic is without persons.
            if n % 3 != 0 {
                properties["$process_person_profile"] = false.into();
            }
            let event = event(&world.team, "$pageview", &format!("user-{}", n % 500), n, &properties);
            let mut event = event;
            event.uuid = uuid::Uuid::nil();
            event.encode().unwrap().to_vec()
        });
        Self {
            templates: templates.collect(),
            end: 0.into(),
            more: Notify::new(),
            position: Mutex::new(Position {
                committed: 0,
                prepared: None,
            }),
        }
    }

    fn add(&self, count: u64) {
        self.end
            .fetch_add(count, std::sync::atomic::Ordering::SeqCst);
        self.more.notify_waiters();
    }

    fn end(&self) -> u64 {
        self.end.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn record(&self, offset: Offset) -> Bytes {
        let mut record = self.templates[offset as usize % self.templates.len()].clone();
        let uuid = uuid::Uuid::from_u128(u128::from(offset) | 7 << 100).to_string();
        let place = b"00000000-0000-0000-0000-000000000000";
        let at = record.windows(36).position(|part| part == place).unwrap();
        record[at..at + 36].copy_from_slice(uuid.as_bytes());
        record.into()
    }
}

#[async_trait]
impl DurableLog for Generated {
    fn log_id(&self) -> &str {
        "generated"
    }

    async fn append(&self, _: Stream, _: Vec<Bytes>) -> Result<Offset, LogError> {
        Err(LogError::Full)
    }

    async fn read(
        &self,
        _: Stream,
        from: Offset,
        until: Option<Offset>,
        max_bytes: usize,
    ) -> Result<Batch, LogError> {
        let mut batch = Batch {
            entries: vec![],
            next: from,
        };
        let mut size = 0;
        while batch.next < until.unwrap_or(self.end()) {
            let payload = self.record(batch.next);
            size += payload.len() + RECORD_OVERHEAD;
            if size > max_bytes {
                break;
            }
            let offset = batch.next;
            batch
                .entries
                .push(Entry::Record(Record { offset, payload }));
            batch.next += 1;
        }
        Ok(batch)
    }

    async fn wait_for(&self, stream: Stream, offset: Offset) -> Result<(), LogError> {
        loop {
            let mut more = std::pin::pin!(self.more.notified());
            more.as_mut().enable();
            if stream == Stream::Events && self.end() > offset {
                return Ok(());
            }
            more.await;
        }
    }

    async fn bounds(&self, stream: Stream) -> Result<Range<Offset>, LogError> {
        Ok(0..if stream == Stream::Events {
            self.end()
        } else {
            0
        })
    }

    async fn register(&self, _: Stream, _: Consumer, _: Start) -> Result<Position, LogError> {
        Ok(*self.position.lock().await)
    }

    async fn unregister(&self, _: Stream, _: Consumer) -> Result<(), LogError> {
        Ok(())
    }

    async fn reset(&self, _: Stream, _: Consumer, _: Start) -> Result<Position, LogError> {
        unimplemented!()
    }

    async fn position(&self, _: Stream, _: Consumer) -> Result<Position, LogError> {
        Ok(*self.position.lock().await)
    }

    async fn prepare(&self, s: Stream, c: Consumer, end: Offset) -> Result<String, LogError> {
        let mut position = self.position.lock().await;
        position.prepared = Some(end);
        let (id, start) = (self.log_id(), position.committed);
        Ok(format!("{id}:{}:{}:{start}-{end}", s.name(), c.name()))
    }

    async fn commit(&self, _: Stream, _: Consumer, next: Offset) -> Result<(), LogError> {
        *self.position.lock().await = Position {
            committed: next,
            prepared: None,
        };
        Ok(())
    }
}

/// Processor seconds of this process, and its memory and highest memory in MiB.
fn own_usage() -> (f64, u64, u64) {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let after_name = stat.rsplit_once(')').unwrap().1;
    let fields: Vec<_> = after_name.split_whitespace().collect();
    let ticks: f64 = fields[11..13]
        .iter()
        .map(|field| field.parse::<f64>().unwrap())
        .sum();
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let field = |name: &str| {
        let line = status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .unwrap();
        line.split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            / 1024
    };
    (ticks / 100.0, field("VmRSS:"), field("VmHWM:"))
}

/// How fast a backlog is worked off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "a measurement"]
async fn measure_throughput() {
    const EVENTS: u64 = 400_000;
    let server = Server::start(22611, "2g", "2").await;
    let world = world(|_| {}).await;
    let mut context = with(&world, server.database("speed").await);
    let log = Arc::new(Generated::new(&world));
    let size = log.record(0).len();
    context.log = log.clone();
    log.add(1000);
    drain(&context, fast()).await;
    let (cpu, idle, _) = own_usage();
    let (server_cpu, _) = server.usage();
    let started = Instant::now();
    log.add(EVENTS);
    let options = Options {
        interval: Duration::from_secs(5),
        ..Options::default()
    };
    // A slow machine shows a number too.
    drain_within(Duration::from_secs(600), &context, options).await;
    let time = started.elapsed().as_secs_f64();
    let (cpu_after, _, most) = own_usage();
    let (server_cpu_after, server_memory) = server.usage();
    println!("record size {size} bytes");
    println!("{:.0} events/s", EVENTS as f64 / time);
    let per_event = |seconds: f64| seconds / EVENTS as f64 * 1e6;
    println!(
        "app: {:.1} us of CPU per event, {idle} MiB before, {most} MiB at most",
        per_event(cpu_after - cpu)
    );
    println!(
        "ClickHouse: {:.1} us of CPU per event, {} MiB",
        per_event(server_cpu_after - server_cpu),
        server_memory >> 20
    );
    let stored = number(&context.clickhouse, "SELECT count() FROM events").await;
    assert_eq!(stored as u64, EVENTS + 1000);
}

/// Steady traffic for a minute, with the real pauses.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "a measurement"]
async fn measure_parts() {
    let server = Server::start(22612, "2g", "2").await;
    let world = world(|_| {}).await;
    for (rate, seconds) in [(0.02, 0), (5.0, 60), (500.0, 60)] {
        let database = format!("rate_{}", (rate * 100.0) as u64);
        let mut context = with(&world, server.database(&database).await);
        let log = Arc::new(Generated::new(&world));
        context.log = log.clone();
        let (cpu, ..) = own_usage();
        let (server_cpu, _) = server.usage();
        let started = Instant::now();
        let mut events = 0;
        if seconds == 0 {
            // One event in 50 seconds is one insert each. Here without the waiting: 100
            // events, which is 83 minutes.
            for _ in 0..100 {
                log.add(1);
                drain(&context, fast()).await;
                events += 1;
            }
        } else {
            let produce = async {
                let mut timer = tokio::time::interval(Duration::from_millis(200));
                while started.elapsed() < Duration::from_secs(seconds) {
                    timer.tick().await;
                    let due = (started.elapsed().as_secs_f64() * rate) as u64;
                    log.add(due - events);
                    events = due;
                }
            };
            let consume = async {
                app_ingest::Consumer::open(context.clone(), Options::default())
                    .await
                    .run()
                    .await;
            };
            tokio::select! { () = produce => {} () = consume => {} }
        }
        let time = started.elapsed().as_secs_f64();
        let (cpu_after, memory, _) = own_usage();
        let (server_cpu_after, server_memory) = server.usage();
        let clickhouse = &context.clickhouse;
        clickhouse
            .statement("SYSTEM FLUSH LOGS")
            .execute()
            .await
            .unwrap();
        let parts = "SELECT count() FROM system.parts WHERE active AND table = 'events' \
             AND database = currentDatabase()";
        let new = "SELECT count() FROM system.part_log WHERE event_type = 'NewPart' \
             AND table = 'events' AND database = currentDatabase()";
        let merges = "SELECT count() FROM system.part_log WHERE event_type = 'MergeParts' \
             AND table = 'events' AND database = currentDatabase()";
        println!(
            "{rate}/s: {events} events in {time:.0} s, {} inserts, {} merges, {} parts now; \
             app {:.1}% of a CPU and {memory} MiB, ClickHouse {:.1}% and {} MiB",
            number(clickhouse, new).await,
            number(clickhouse, merges).await,
            number(clickhouse, parts).await,
            (cpu_after - cpu) / time * 100.0,
            (server_cpu_after - server_cpu) / time * 100.0,
            server_memory >> 20,
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "a measurement"]
async fn measure_fsync() {
    let server = Server::start(22613, "2g", "2").await;
    let world = world(|_| {}).await;
    for size in [1_usize, 25, 2500] {
        for fsync in [1, 0] {
            let database = format!("fsync_{fsync}_{size}");
            let mut context = with(&world, server.database(&database).await);
            let change = format!(
                "ALTER TABLE events MODIFY SETTING fsync_after_insert = {fsync}, fsync_part_directory = {fsync}"
            );
            context
                .clickhouse
                .statement(change)
                .execute()
                .await
                .unwrap();
            let log = Arc::new(Generated::new(&world));
            context.log = log.clone();
            log.add(40 * size as u64);
            let options = Options {
                batch_events: size,
                ..fast()
            };
            drain(&context, options).await;
            context
                .clickhouse
                .statement("SYSTEM FLUSH LOGS")
                .execute()
                .await
                .unwrap();
            let times: Vec<Value> = context
                .clickhouse
                .statement(
                    "SELECT count() AS n, round(quantile(0.5)(query_duration_ms)) AS middle, \
                     max(query_duration_ms) AS most, \
                     round(avg(ProfileEvents['FileSync']), 1) AS syncs, \
                     round(avg(ProfileEvents['FileSyncElapsedMicroseconds']) / 1000, 1) AS sync_ms \
                     FROM system.query_log WHERE type = 'QueryFinish' AND query_kind = 'Insert' \
                     AND current_database = currentDatabase() AND query LIKE 'INSERT INTO events (%'",
                )
                .rows()
                .await
                .unwrap();
            println!("{size} events, fsync {fsync}: {}", times[0]);
        }
    }
}

/// What an idle server costs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "a measurement"]
async fn measure_idle() {
    let world = world(|_| {}).await;
    let run = app_ingest::run(
        world.context.clone(),
        tokio_util::sync::CancellationToken::new(),
    );
    let (cpu, ..) = own_usage();
    assert!(
        tokio::time::timeout(Duration::from_secs(20), run)
            .await
            .is_err()
    );
    let (cpu_after, memory, _) = own_usage();
    println!(
        "idle: {memory} MiB, {:.2}% of a CPU",
        (cpu_after - cpu) / 20.0 * 100.0
    );
}
