//! What happens to a request after its body has arrived.

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use app_core::context::Context;
use app_core::event::{CapturedEvent, LogRecord as _};
use app_core::log::{LogError, Stream};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use tokio::time::timeout;

use crate::intake::{Intake, TURNS};

/// Runs `work` to its end, even if the client leaves: page unloads do that right after
/// sending, and the request is complete. `None` if it panicked.
pub async fn finish<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
) -> Option<T> {
    tokio::spawn(work).await.ok()
}

/// Tells the project that something was refused. The answer to the SDK does not depend on it.
pub async fn notify(context: &Context, notices: Vec<Bytes>) {
    // A failure is logged there.
    let _ = append(context, Stream::Events, notices).await;
}

pub fn notice(
    token: &str,
    now: DateTime<Utc>,
    reason: &str,
    event: &str,
    text: &str,
) -> Option<Bytes> {
    CapturedEvent::refused(token, now, reason, event, text)
        .encode()
        .ok()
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

/// Longest time until a request gets its turn. Clients wait 10 s or more, and those that
/// have left cannot send it again.
const TURN_TIME: Duration = Duration::from_secs(20);

/// Memory for events whose text has this size: for the text, for the records with their
/// spare capacity, and what small events need besides, which can have 32 bytes.
pub fn events_need(text: usize) -> usize {
    text.saturating_mul(3 + 1400 / 32)
}

/// Runs work that needs the processor. If it is known to `need` much memory, it waits
/// for its turn, so that large requests do not take the memory from each other and all
/// fail, and leaves the async threads. `None` if that took too long.
pub async fn compute<T: Send + 'static>(
    intake: &Intake,
    need: Option<usize>,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let Some(need) = need else {
        return Some(work());
    };
    let unit = (intake.budget.working() / TURNS as usize).max(1);
    let turns = u32::try_from(need.div_ceil(unit)).unwrap_or(TURNS);
    let turns = turns.clamp(TURNS / 4, TURNS);
    let turn = intake.settings.decoding.acquire_many(turns);
    let _turn = timeout(TURN_TIME, turn).await.ok()?.ok()?;
    tokio::task::spawn_blocking(work).await.ok()
}
