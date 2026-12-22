//! Room for recursion.

use super::error::{Error, Result, Span};

/// Levels of a tree that are handled on one stack. In debug builds, a level of the
/// parser needs up to 55 KB, and threads have 2 MB.
const LEVELS: usize = 16;

/// Runs `inner`, on a new stack for every 16th level. Ordinary queries are not that
/// deep.
pub(super) fn with_room<T: Send>(
    depth: usize,
    inner: impl FnOnce() -> Result<T> + Send,
) -> Result<T> {
    if depth == 0 || !depth.is_multiple_of(LEVELS) {
        return inner();
    }
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(4 << 20);
        match thread.spawn_scoped(scope, inner) {
            Ok(thread) => thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(_) => Err(Error::new(
                "The server has no room for such a deep query now.",
                Span::default(),
            )),
        }
    })
}
