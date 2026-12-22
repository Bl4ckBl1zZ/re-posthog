//! What happens to a request after its body has arrived.

use std::sync::atomic::{AtomicI64, Ordering};

use app_core::context::Context;
use app_core::log::{LogError, Stream};
use bytes::Bytes;

use crate::intake::{DECODERS, INLINE_BYTES, Intake};

/// Runs `work` to its end, even if the client leaves: page unloads do that right after
/// sending, and the request is complete. `None` if it panicked.
pub async fn finish<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
) -> Option<T> {
    tokio::spawn(work).await.ok()
}

/// All records of a request in one append, so that they share one fsync.
pub async fn append(
    context: &Context,
    stream: Stream,
    records: Vec<Bytes>,
) -> Result<(), LogError> {
    if records.is_empty() {
        return Ok(());
    }
    let result = context.log.append(stream, records).await;
    if let Err(error) = &result {
        report(error);
    }
    result.map(|_| ())
}

/// What a record uses: its buffer grew by doubling.
pub fn memory(record: &Bytes) -> usize {
    record.len() * 2 + 64
}

/// At most one line every 10 seconds, as every request fails while the log is full.
fn report(error: &LogError) {
    static NEXT: AtomicI64 = AtomicI64::new(0);
    let now = chrono::Utc::now().timestamp();
    let next = NEXT.load(Ordering::Relaxed);
    let swap = |next| NEXT.compare_exchange(next, now + 10, Ordering::Relaxed, Ordering::Relaxed);
    if now >= next && swap(next).is_ok() {
        tracing::error!(%error, "the log did not take a request");
    }
}

/// Runs work that needs the processor, but not on an async thread if it can take
/// long: `body` is large, or something is `wrapped` around the JSON.
pub async fn compute<T: Send + 'static>(
    intake: &Intake,
    body: usize,
    wrapped: bool,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    if body <= INLINE_BYTES && !wrapped {
        return Some(work());
    }
    // The work needs up to 4 times the memory of the body. Large ones run alone, since
    // together they would take it from each other, and all fail.
    let turns = match body.div_ceil(1024 * 1024) {
        0..=2 => 1,
        3..=8 => 2,
        _ => DECODERS,
    };
    let _permits = intake.settings.decoding.acquire_many(turns).await.ok()?;
    tokio::task::spawn_blocking(work).await.ok()
}
