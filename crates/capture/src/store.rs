//! Writes records to the log.

use std::sync::atomic::{AtomicI64, Ordering};

use app_core::context::Context;
use app_core::log::{LogError, Stream};
use bytes::Bytes;

use crate::intake::{Hold, Intake};

/// All records of a request in one append, so that they share one fsync. Goes on if
/// the client leaves: page unloads do that right after sending.
pub async fn append(
    context: &Context,
    stream: Stream,
    records: Vec<Bytes>,
    hold: Hold,
) -> Result<(), LogError> {
    if records.is_empty() {
        return Ok(());
    }
    let log = context.log.clone();
    let task = tokio::spawn(async move {
        let result = log.append(stream, records).await;
        drop(hold);
        result
    });
    let result = task.await.unwrap_or_else(|error| {
        let error = format!("append ended early: {error}");
        Err(LogError::Unavailable(error))
    });
    if let Err(error) = &result {
        report(error);
    }
    result.map(|_| ())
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

/// Runs work that needs the processor, but not on an async thread if it can take long.
pub async fn compute<T: Send + 'static>(
    intake: &Intake,
    long: bool,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    if !long {
        return Some(work());
    }
    let _permit = intake.cpu.acquire().await.ok()?;
    tokio::task::spawn_blocking(work).await.ok()
}
