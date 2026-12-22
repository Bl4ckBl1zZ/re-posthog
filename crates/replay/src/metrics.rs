use std::sync::atomic::{AtomicI64, AtomicU64, Ordering::Relaxed};

use app_core::context::Context;
use app_core::log::{Consumer, Stream};
use chrono::Utc;
use serde::Serialize;

macro_rules! metrics {
    ($($(#[$doc:meta])* $name:ident,)*) => {
        pub(crate) struct Counters {
            $(pub $name: AtomicU64,)*
            /// Milliseconds, 0 if nothing waits.
            pub oldest: AtomicI64,
        }

        /// What this process did since it started, and how far behind it is now.
        #[derive(Debug, Clone, Default, PartialEq, Serialize)]
        pub struct Metrics {
            $($(#[$doc])* pub $name: u64,)*
            /// Records in the log that are not stored yet.
            pub lag_records: u64,
            /// Age of the batch that is being stored, from its first upload.
            pub lag_seconds: f64,
        }

        pub(crate) static COUNTERS: Counters = Counters {
            $($name: AtomicU64::new(0),)*
            oldest: AtomicI64::new(0),
        };

        impl Counters {
            fn read(&self) -> Metrics {
                Metrics {
                    $($name: self.$name.load(Relaxed),)*
                    ..Metrics::default()
                }
            }
        }
    };
}

metrics! {
    /// Uploads stored, also those that another copy of the upload replaces.
    blocks,
    files,
    /// Size of the uploads as JSON.
    raw_bytes,
    /// The same, compressed.
    stored_bytes,
    dropped_unknown_token,
    dropped_disabled,
    dropped_deleted,
    /// No item had a time.
    dropped_empty,
    /// More than 7 days away from the time of the upload.
    dropped_wrong_time,
    /// The same upload again.
    dropped_repeated,
    /// The id of the recording or the window is not one that an SDK makes.
    dropped_wrong_id,
    /// More than 128 MB of events.
    dropped_too_large,
    /// Texts of the console that cannot be searched, as an upload had too many.
    skipped_logs,
    /// Items without a time in uploads that were stored.
    skipped_items,
    /// Records that nothing can read. They are kept under `replay-unreadable/`
    /// for 30 days.
    unreadable_records,
    /// Records that the log lost.
    lost_records,
    /// Failed attempts. Each is tried again.
    errors,
    recordings_expired,
    files_deleted,
    /// Written again without the recordings that are gone.
    files_erased,
    /// Files that no row points to, when the job last looked. After a crash there can be
    /// one. Many mean that ClickHouse lost data: they are deleted after 30 days.
    files_without_rows,
    /// Files that a player asked for and that are gone.
    files_missing,
}

pub(crate) fn add(counter: &AtomicU64, value: usize) {
    counter.fetch_add(value as u64, Relaxed);
}

/// For the metrics endpoint of the server.
pub async fn metrics(context: &Context) -> anyhow::Result<Metrics> {
    let end = context.log.bounds(Stream::Replay).await?.end;
    let position = context.log.position(Stream::Replay, Consumer::Ingest);
    let oldest = COUNTERS.oldest.load(Relaxed);
    let age = if oldest == 0 {
        0
    } else {
        Utc::now().timestamp_millis() - oldest
    };
    Ok(Metrics {
        lag_records: end.saturating_sub(position.await?.committed),
        lag_seconds: age.max(0) as f64 / 1000.0,
        ..COUNTERS.read()
    })
}
