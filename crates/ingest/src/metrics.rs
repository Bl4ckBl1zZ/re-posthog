//! Numbers about this module since the start of the server.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed};

use app_core::event::{CapturedEvent, CapturedReplay, LogRecord};
use app_core::log::{Consumer, DurableLog, Entry, Offset, Stream};
use chrono::{DateTime, Utc};
use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Serialize, utoipa::ToSchema)]
pub struct Metrics {
    pub events_stored: u64,
    /// Events that show only the short properties of their person, because large persons had
    /// very many events at once. The person itself has all of them.
    pub events_shortened: u64,
    /// By reason. `duplicate` is normal: SDKs send again when they get no answer.
    pub events_skipped: BTreeMap<&'static str, u64>,
    /// Events set aside on disk because their project keeps failing, while others work.
    /// They are stored as soon as it works again.
    pub events_parked: u64,
    /// Exceptions that wait on disk until their source maps are loaded, for some minutes at
    /// most. Everything else goes on.
    pub exceptions_waiting: u64,
    /// Since when the oldest of them does, in seconds, or 0.
    pub exceptions_waiting_seconds: u64,
    /// Files with events that are set aside or wait, of which some cannot be read any more,
    /// for example because the disk lost data. These events are kept for 30 days in
    /// `ingest/parked` or `ingest/waiting`, in files with the ending `damaged`.
    pub parked_files_damaged: u64,
    /// What does not go on until somebody does something, by part: `ingest`,
    /// `mirror_events` or `mirror_replay`, with the reason.
    pub stopped: BTreeMap<&'static str, String>,
    pub records_lost: u64,
    pub batches: u64,
    /// Inserts since the last one that made the sessions of its events too. Above 0, the table of
    /// sessions cannot be written: events are stored, and their sessions made again later, over
    /// and over. The log has the reason.
    pub inserts_without_sessions: u64,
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
    /// Age of the oldest record that waits, or 0 if none does.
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
    /// What is set aside has been read.
    pub is_open: AtomicBool,
    pub events_stored: AtomicU64,
    pub events_shortened: AtomicU64,
    pub events_parked: AtomicU64,
    pub exceptions_waiting: AtomicU64,
    /// Unix time, or 0.
    pub waiting_since: AtomicI64,
    pub parked_files_damaged: AtomicU64,
    pub records_lost: AtomicU64,
    pub batches: AtomicU64,
    pub inserts_without_sessions: AtomicU64,
    pub last_batch_events: AtomicU64,
    pub last_batch_bytes: AtomicU64,
    pub last_batch_ms: AtomicU64,
    pub events: MirrorCounters,
    pub replay: MirrorCounters,
    skipped: Mutex<BTreeMap<&'static str, u64>>,
    errors: Mutex<BTreeMap<&'static str, u64>>,
    stopped: Mutex<BTreeMap<&'static str, String>>,
}

/// Whether an event that is not in ClickHouse can still come, though ingestion is past it.
/// `true` as well as long as nobody knows, which is until the consumer is open. Read it
/// before looking for the event: whatever goes on in the meantime, an event is stored before
/// it is not set aside any more.
pub fn may_be_set_aside() -> bool {
    let c = &*COUNTERS;
    !c.is_open.load(Relaxed)
        || c.events_parked.load(Relaxed) > 0
        || c.exceptions_waiting.load(Relaxed) > 0
}

#[derive(Default)]
pub struct MirrorCounters {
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

    /// An insert of events, with their sessions or without.
    pub fn stored(&self, has_sessions: bool) {
        if has_sessions {
            self.inserts_without_sessions.store(0, Relaxed);
        } else {
            self.inserts_without_sessions.fetch_add(1, Relaxed);
        }
    }

    pub fn error(&self, step: &'static str) {
        *lock(&self.errors).entry(step).or_default() += 1;
    }

    /// Until [`goes_on`](Self::goes_on).
    pub fn stopped(&self, part: &'static str, reason: String) {
        tracing::error!(part, reason, "stopped");
        lock(&self.stopped).insert(part, reason);
    }

    pub fn goes_on(&self, part: &'static str) {
        lock(&self.stopped).remove(part);
    }
}

/// When the first readable record was received.
async fn oldest(
    log: &dyn DurableLog,
    stream: Stream,
    mut waiting: Range<Offset>,
) -> Option<DateTime<Utc>> {
    while waiting.start < waiting.end {
        let batch = log.read(stream, waiting.start, None, 1).await.ok()?;
        for entry in &batch.entries {
            let Entry::Record(record) = entry else {
                continue;
            };
            let received = match stream {
                Stream::Replay => {
                    CapturedReplay::decode(&record.payload).map(|replay| replay.received_at)
                }
                _ => CapturedEvent::decode(&record.payload).map(|event| event.received_at),
            };
            if let Ok(received) = received {
                return Some(received);
            }
        }
        waiting.start = batch.next.max(waiting.start + 1);
    }
    None
}

/// The current numbers, for a status page.
pub async fn metrics(log: &dyn DurableLog) -> Metrics {
    let c = &*COUNTERS;
    let lag = async |stream, consumer| {
        let position = log.position(stream, consumer).await.ok()?;
        let end = log.bounds(stream).await.ok()?.end;
        let oldest = oldest(log, stream, position.committed..end).await;
        let age = oldest.map_or(0, |oldest| (Utc::now() - oldest).num_seconds());
        Some(Lag {
            records: end.saturating_sub(position.committed),
            seconds: age.max(0).unsigned_abs(),
        })
    };
    let mirror = async |stream, counters: &MirrorCounters| {
        Some(Mirror {
            backlog: lag(stream, Consumer::Mirror).await?,
            sent: counters.sent.load(Relaxed),
            refused: counters.refused.load(Relaxed),
            given_up: counters.given_up.load(Relaxed),
        })
    };
    let events_skipped = lock(&c.skipped).clone();
    let errors = lock(&c.errors).clone();
    let stopped = lock(&c.stopped).clone();
    Metrics {
        events_stored: c.events_stored.load(Relaxed),
        events_shortened: c.events_shortened.load(Relaxed),
        events_skipped,
        events_parked: c.events_parked.load(Relaxed),
        exceptions_waiting: c.exceptions_waiting.load(Relaxed),
        exceptions_waiting_seconds: match c.waiting_since.load(Relaxed) {
            0 => 0,
            since => u64::try_from(Utc::now().timestamp() - since).unwrap_or(0),
        },
        parked_files_damaged: c.parked_files_damaged.load(Relaxed),
        stopped,
        records_lost: c.records_lost.load(Relaxed),
        batches: c.batches.load(Relaxed),
        inserts_without_sessions: c.inserts_without_sessions.load(Relaxed),
        last_batch_events: c.last_batch_events.load(Relaxed),
        last_batch_bytes: c.last_batch_bytes.load(Relaxed),
        last_batch_ms: c.last_batch_ms.load(Relaxed),
        errors,
        ingest: lag(Stream::Events, Consumer::Ingest)
            .await
            .unwrap_or_default(),
        mirror_events: mirror(Stream::Events, &c.events).await,
        mirror_replay: mirror(Stream::Replay, &c.replay).await,
    }
}
