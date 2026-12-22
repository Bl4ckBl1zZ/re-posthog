//! Numbers about this module since the start of the server.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use app_core::log::{Consumer, DurableLog, Stream};
use chrono::Utc;
use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Serialize, utoipa::ToSchema)]
pub struct Metrics {
    pub events_stored: u64,
    /// By reason. `duplicate` is normal: SDKs send again when they get no answer.
    pub events_skipped: BTreeMap<&'static str, u64>,
    /// Events set aside on disk because the lookup of their project keeps failing.
    /// Other projects go on. These are stored as soon as the lookup works.
    pub events_parked: u64,
    pub records_lost: u64,
    pub batches: u64,
    pub last_batch_events: u64,
    /// Size of the insert.
    pub last_batch_bytes: u64,
    pub last_batch_ms: u64,
    /// Failed attempts by step. Each is tried again.
    pub errors: BTreeMap<&'static str, u64>,
    pub ingest: Lag,
    pub mirror_events: Option<Mirror>,
    pub mirror_replay: Option<Mirror>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, utoipa::ToSchema)]
pub struct Lag {
    pub records: u64,
    /// Age of the last record that was finished, or 0 if none waits.
    pub seconds: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, utoipa::ToSchema)]
pub struct Mirror {
    pub backlog: Lag,
    pub sent: u64,
    /// Not taken by the old instance, and not sent again.
    pub refused: u64,
    /// Left out because the old instance was away for too long.
    pub given_up: u64,
}

#[derive(Default)]
pub struct Counters {
    pub events_stored: AtomicU64,
    pub events_parked: AtomicU64,
    pub records_lost: AtomicU64,
    pub batches: AtomicU64,
    pub last_batch_events: AtomicU64,
    pub last_batch_bytes: AtomicU64,
    pub last_batch_ms: AtomicU64,
    /// When the last finished record was received, in milliseconds.
    pub finished_at: AtomicI64,
    pub events: MirrorCounters,
    pub replay: MirrorCounters,
    skipped: Mutex<BTreeMap<&'static str, u64>>,
    errors: Mutex<BTreeMap<&'static str, u64>>,
}

#[derive(Default)]
pub struct MirrorCounters {
    pub finished_at: AtomicI64,
    pub sent: AtomicU64,
    pub refused: AtomicU64,
    pub given_up: AtomicU64,
}

pub static COUNTERS: std::sync::LazyLock<Counters> = std::sync::LazyLock::new(Counters::default);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Counters {
    pub fn skipped(&self, reason: &'static str) {
        *lock(&self.skipped).entry(reason).or_default() += 1;
    }

    pub fn error(&self, step: &'static str) {
        *lock(&self.errors).entry(step).or_default() += 1;
    }
}

/// The current numbers, for a status page.
pub async fn metrics(log: &dyn DurableLog) -> Metrics {
    let c = &*COUNTERS;
    let lag = async |stream, consumer, finished_at: &AtomicI64| {
        let position = log.position(stream, consumer).await.ok()?;
        let end = log.bounds(stream).await.ok()?.end;
        let records = end.saturating_sub(position.committed);
        let age = Utc::now().timestamp_millis() - finished_at.load(Relaxed);
        // Nothing was finished since the start.
        let known = records > 0 && finished_at.load(Relaxed) > 0;
        let age = if known { age.max(0) } else { 0 };
        Some(Lag {
            records,
            seconds: Duration::from_millis(age.unsigned_abs()).as_secs(),
        })
    };
    let mirror = async |stream, counters: &MirrorCounters| {
        Some(Mirror {
            backlog: lag(stream, Consumer::Mirror, &counters.finished_at).await?,
            sent: counters.sent.load(Relaxed),
            refused: counters.refused.load(Relaxed),
            given_up: counters.given_up.load(Relaxed),
        })
    };
    let events_skipped = lock(&c.skipped).clone();
    let errors = lock(&c.errors).clone();
    Metrics {
        events_stored: c.events_stored.load(Relaxed),
        events_skipped,
        events_parked: c.events_parked.load(Relaxed),
        records_lost: c.records_lost.load(Relaxed),
        batches: c.batches.load(Relaxed),
        last_batch_events: c.last_batch_events.load(Relaxed),
        last_batch_bytes: c.last_batch_bytes.load(Relaxed),
        last_batch_ms: c.last_batch_ms.load(Relaxed),
        errors,
        ingest: lag(Stream::Events, Consumer::Ingest, &c.finished_at)
            .await
            .unwrap_or_default(),
        mirror_events: mirror(Stream::Events, &c.events).await,
        mirror_replay: mirror(Stream::Replay, &c.replay).await,
    }
}
