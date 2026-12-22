//! Work that keeps a processor busy.

use tokio::sync::Semaphore;

use crate::hogql::{self, Span, with_stack};

/// As many as the machine has processors, so that long texts do not stop everything
/// else.
static ROOM: Semaphore = Semaphore::const_new(2);

/// Runs `work` away from the threads that answer requests. Reading and compiling
/// HogQL belong here.
pub(crate) async fn aside<T, E>(
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<T, E>
where
    T: Send + 'static,
    E: From<hogql::Error> + Send + 'static,
{
    let permit = ROOM.acquire().await.ok();
    let task = tokio::task::spawn_blocking(move || {
        // Kept until the work ends, also when nobody waits for it any more.
        let _permit = permit;
        with_stack(|| Ok(work()))
    });
    match task.await {
        Ok(result) => result?,
        Err(error) => match error.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(_) => Err(hogql::Error::new("The server is stopping.", Span::default()).into()),
        },
    }
}
