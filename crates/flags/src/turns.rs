//! Who may compile many patterns now. Those of one project can take 128 MB, so only a few do it
//! at the same time. Flags without large patterns never wait for a turn.

use std::time::Duration;

use app_core::error::ApiError;
use serde_json::Value;
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::matching;

/// Below this nobody has to wait.
const LARGE: usize = 8 << 20;
/// Of definitions.
pub const BUILDS: usize = 2;
const BUILD_WAIT: Duration = Duration::from_secs(20);
/// For somebody who saves or lists flags.
const CHECK_WAIT: Duration = Duration::from_secs(10);

/// To be moved to the thread that does the work: it ends there, also after a panic.
pub type Turn = Option<SemaphorePermit<'static>>;

/// Whether the patterns in these filters may take much memory. Compiles nothing.
pub fn are_large<'a>(filters: impl IntoIterator<Item = &'a Value>) -> bool {
    let mut open: Vec<&Value> = filters.into_iter().collect();
    let mut sum = 0_usize;
    while let Some(value) = open.pop() {
        match value {
            Value::Array(items) => open.extend(items),
            Value::Object(fields) => {
                let operator = fields.get("operator").and_then(Value::as_str);
                if let Some("regex" | "not_regex") = operator
                    && let Some(pattern) = fields.get("value")
                {
                    sum = sum.saturating_add(matching::most_memory(pattern));
                    if sum > LARGE {
                        return true;
                    }
                }
                open.extend(fields.values());
            }
            _ => {}
        }
    }
    false
}

/// Before definitions are built.
pub async fn build(are_large: bool) -> Result<Turn, ApiError> {
    static TURNS: Semaphore = Semaphore::const_new(BUILDS);
    take(&TURNS, are_large, BUILD_WAIT).await
}

/// Before many flags and cohorts become values, which can take a hundred times their text.
pub async fn read(weight: usize) -> Result<Turn, ApiError> {
    static TURNS: Semaphore = Semaphore::const_new(1);
    take(&TURNS, is_much(weight), BUILD_WAIT).await
}

/// Before the filters of many flags become values for a list.
pub async fn show(weight: usize) -> Result<Turn, ApiError> {
    static TURNS: Semaphore = Semaphore::const_new(1);
    take(&TURNS, is_much(weight), CHECK_WAIT).await
}

pub fn is_much(weight: usize) -> bool {
    weight > LARGE
}

/// Before the patterns of a flag that somebody saves are compiled. Nobody who has this waits
/// for a build.
pub async fn check(are_large: bool) -> Result<Turn, ApiError> {
    static TURNS: Semaphore = Semaphore::const_new(1);
    take(&TURNS, are_large, CHECK_WAIT).await
}

async fn take(turns: &'static Semaphore, needed: bool, wait: Duration) -> Result<Turn, ApiError> {
    if !needed {
        return Ok(None);
    }
    match tokio::time::timeout(wait, turns.acquire()).await {
        Ok(turn) => turn.map(Some).map_err(ApiError::internal),
        Err(_) => {
            let detail = "The server is busy with other large flags. Try again.";
            Err(ApiError::Unavailable(detail.into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_large_patterns_wait() {
        let filters = |pattern: &str, count: usize| {
            let one = json!({"key": "a", "operator": "regex", "value": pattern});
            json!({"groups": [{"properties": vec![one; count]}]})
        };
        assert!(!are_large([&filters(r"^\w+@example\.com$", 50)]));
        assert!(!are_large([&filters("(", 1000)]));
        assert!(!are_large([&json!({"groups": [{"properties": [
            {"key": "a", "operator": "exact", "value": r"\w{200}"}]}]})]));
        assert!(are_large([&filters(r"\w{200}", 1)]));
        assert!(are_large([&filters(r"\w{20}", 10)]));
        assert!(are_large([&filters("(?<=x{0,20000})a", 3)]));
    }

    #[tokio::test]
    async fn a_turn_ends_with_the_thread_that_has_it() {
        let (one, two) = (build(true).await.unwrap(), build(true).await.unwrap());
        assert!(build(false).await.unwrap().is_none());
        let short = Duration::from_millis(50);
        assert!(tokio::time::timeout(short, build(true)).await.is_err());
        let work = tokio::task::spawn_blocking(move || {
            let _turn = one;
            panic!("on purpose");
        });
        assert!(work.await.is_err());
        let again = tokio::time::timeout(short, build(true)).await;
        assert!(again.unwrap().unwrap().is_some());
        drop(two);
        // Saving has turns of its own.
        assert!(check(true).await.unwrap().is_some());
    }
}
