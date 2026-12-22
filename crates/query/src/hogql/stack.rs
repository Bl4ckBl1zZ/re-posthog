//! Room for recursion.

use std::cell::Cell;

use super::error::{Error, Result, Span};

/// Trees have up to 200 levels, and in debug builds one level needs up to 100 KB.
/// Threads have only 2 MB. The system gives memory for the part that is used.
const STACK: usize = 32 << 20;

thread_local! {
    static LARGE: Cell<bool> = const { Cell::new(false) };
}

/// Runs `inner` on a large stack. It costs a thread, unless this is one already.
pub(crate) fn with_stack<T: Send>(inner: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    if LARGE.get() {
        return inner();
    }
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(STACK);
        let started = thread.spawn_scoped(scope, || {
            LARGE.set(true);
            inner()
        });
        match started {
            Ok(thread) => thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(_) => Err(Error::new(
                "The server has no room for this query now.",
                Span::default(),
            )),
        }
    })
}
