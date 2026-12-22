use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use app_core::log::{Offset, Position, Stream};

use super::stream::lock;

/// How close a stream is to refusing records. Consumed records that are only kept
/// for [`Limits::retention`](super::Limits::retention) do not count, since they
/// are deleted when space is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Ok,
    /// Half of the space is used.
    Warning,
    /// 80% of the space is used.
    Critical,
    /// A record of 64 KB does not fit, or an append was refused in the last minute
    /// and nothing was stored or deleted since.
    Full,
}

#[derive(Debug, Clone)]
pub struct Metrics {
    /// Why writes are refused until a restart. Intake is down: restart, and check
    /// the disk.
    pub refuses_writes: Option<String>,
    pub streams: Vec<StreamMetrics>,
}

/// Counters start at zero when the log is opened.
#[derive(Debug, Clone)]
pub struct StreamMetrics {
    pub stream: Stream,
    pub level: Level,
    /// First kept offset.
    pub first: Offset,
    pub end: Offset,
    pub segments: usize,
    /// All segment files.
    pub size_bytes: u64,
    /// Part of `size_bytes` that every consumer has passed.
    pub consumed_bytes: u64,
    /// Bytes that can still be written before the log is full.
    pub room_bytes: u64,
    pub oldest_record_age: Option<Duration>,
    pub consumers: Vec<ConsumerMetrics>,
    pub appended_records: u64,
    pub appended_bytes: u64,
    /// `append` calls that failed with `Full`.
    pub rejected_appends: u64,
    /// Syncs of segment files. `count` is the number of group commits.
    pub fsync: Latency,
    /// Records that were found to be lost.
    pub lost_records: u64,
    /// Unacknowledged bytes that recovery cut off after a crash.
    pub torn_bytes: u64,
    /// Consumed segments that were deleted before their retention ended.
    pub deleted_early: u64,
    /// `append` calls that failed for another reason than a full log.
    pub failed_appends: u64,
    /// Attempts to delete a segment.
    pub failed_deletes: u64,
    /// What fails at the moment, such as creating or deleting files. Somebody has to
    /// look at the disk or its permissions.
    pub problems: Vec<String>,
    /// Bytes waiting for the writer.
    pub queued_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct ConsumerMetrics {
    pub name: String,
    pub position: Position,
    pub lag_records: u64,
    /// Age of the oldest record that is not committed. Can be slightly too high.
    pub lag_age: Option<Duration>,
}

/// Upper bounds of [`Latency::buckets`] in microseconds.
pub const LATENCY_BOUNDS_US: [u64; 12] = [
    100, 250, 500, 1_000, 2_500, 5_000, 10_000, 25_000, 50_000, 100_000, 500_000, 2_000_000,
];

#[derive(Debug, Clone, Default)]
pub struct Latency {
    pub count: u64,
    pub sum: Duration,
    pub max: Duration,
    /// Counts per bound, not cumulative. The last one is for everything slower.
    pub buckets: [u64; LATENCY_BOUNDS_US.len() + 1],
}

/// Something that fails until it works again.
#[derive(Default)]
pub(super) struct Problem(Mutex<Option<String>>);

impl Problem {
    pub fn set(&self, what: String) {
        let mut problem = lock(&self.0);
        if problem.as_ref() != Some(&what) {
            tracing::error!("disk log: {what}");
        }
        *problem = Some(what);
    }

    pub fn clear(&self) {
        *lock(&self.0) = None;
    }
}

#[derive(Default)]
pub(super) struct Counters {
    pub failed_appends: AtomicU64,
    pub failed_deletes: AtomicU64,
    pub write_problem: Problem,
    pub delete_problem: Problem,
    pub appended_records: AtomicU64,
    pub appended_bytes: AtomicU64,
    pub rejected_appends: AtomicU64,
    pub lost_records: AtomicU64,
    pub torn_bytes: AtomicU64,
    pub deleted_early: AtomicU64,
    pub queued_bytes: AtomicU64,
    fsync_us: AtomicU64,
    fsync_max_us: AtomicU64,
    fsync_buckets: [AtomicU64; LATENCY_BOUNDS_US.len() + 1],
}

impl Counters {
    pub fn problems(&self) -> Vec<String> {
        let problems = [&self.write_problem, &self.delete_problem];
        let problems = problems.into_iter();
        problems.filter_map(|p| lock(&p.0).clone()).collect()
    }

    pub fn synced(&self, took: Duration) {
        let us = u64::try_from(took.as_micros()).unwrap_or(u64::MAX);
        self.fsync_us.fetch_add(us, Relaxed);
        self.fsync_max_us.fetch_max(us, Relaxed);
        let bucket = LATENCY_BOUNDS_US.partition_point(|&bound| bound < us);
        self.fsync_buckets[bucket].fetch_add(1, Relaxed);
    }

    pub fn fsync(&self) -> Latency {
        let buckets = std::array::from_fn(|n| self.fsync_buckets[n].load(Relaxed));
        Latency {
            count: buckets.iter().sum(),
            sum: Duration::from_micros(self.fsync_us.load(Relaxed)),
            max: Duration::from_micros(self.fsync_max_us.load(Relaxed)),
            buckets,
        }
    }
}
