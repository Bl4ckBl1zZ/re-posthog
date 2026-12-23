//! Keeps the source healthy: pauses while it is under load, limits the speed of
//! reading, and stops everything when the operator interrupts.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use super::SourceError;
use super::clickhouse::Probe;
use crate::config::Limits;

/// How long one look at the load counts.
const FRESH: Duration = Duration::from_secs(5);

/// Unused time that can be made up for.
const CREDIT: Duration = Duration::from_secs(10);

/// Every request to the source passes through this. Cheap to clone.
#[derive(Clone)]
pub struct Gate(Arc<Inner>);

struct Inner {
    limits: Limits,
    cancel: CancellationToken,
    state: Mutex<State>,
    /// Told about pauses, for the person at the terminal.
    notify: Box<dyn Fn(&str) + Send + Sync>,
}

#[derive(Default)]
struct State {
    probe: Option<Probe>,
    checked: Option<Instant>,
    paused: Duration,
    /// What the source does not tell.
    unknown: BTreeSet<&'static str>,
    /// When the bytes taken so far are paid for.
    bytes_until: Option<Instant>,
}

/// Load of the machine that ClickHouse runs on. Queries to Postgres wait for it too.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Load {
    pub per_core: Option<f64>,
    /// `OSMemoryAvailable`: free, or used only as a cache.
    pub free_memory: Option<u64>,
    pub merges: u64,
}

impl Load {
    fn too_high(&self, limits: &Limits) -> Option<String> {
        if let Some(load) = self.per_core.filter(|load| *load > limits.max_load) {
            return Some(format!("load per core is {load:.2}"));
        }
        let free = self.free_memory;
        if let Some(free) = free.filter(|free| *free < limits.min_free_memory_bytes) {
            return Some(format!(
                "only {} of memory are left",
                crate::report::bytes(free)
            ));
        }
        (self.merges > limits.max_merges).then(|| format!("{} merges are running", self.merges))
    }
}

impl Gate {
    pub fn new(
        limits: Limits,
        cancel: CancellationToken,
        notify: impl Fn(&str) + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(Inner {
            limits,
            cancel,
            state: Mutex::default(),
            notify: Box::new(notify),
        }))
    }

    pub(super) fn watch(&self, probe: Probe) {
        self.state().probe = Some(probe);
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Time spent waiting for the source to calm down.
    pub fn paused(&self) -> Duration {
        self.state().paused
    }

    /// Returns when the source has room for another request.
    pub async fn wait(&self) -> Result<(), SourceError> {
        let mut paused = Duration::ZERO;
        loop {
            if self.0.cancel.is_cancelled() {
                return Err(SourceError::Cancelled);
            }
            let probe = {
                let state = self.state();
                let fresh = state.checked.is_some_and(|at| at.elapsed() < FRESH);
                if fresh { None } else { state.probe.clone() }
            };
            let Some(probe) = probe else { return Ok(()) };
            // Load that cannot be read does not stop the run: the limits of each
            // query still hold.
            let load = self.run(async { Ok(probe.load().await) }).await?;
            self.note_unknown(load.as_ref());
            let Some(reason) = load.and_then(|load| load.too_high(&self.0.limits)) else {
                self.state().checked = Some(Instant::now());
                return Ok(());
            };
            if paused.is_zero() {
                (self.0.notify)(&format!("paused, the source is busy: {reason}"));
            }
            if paused >= self.0.limits.max_pause {
                return Err(SourceError::Busy(paused));
            }
            let nap = FRESH.min(self.0.limits.max_pause);
            self.sleep(nap).await?;
            paused += nap;
            self.state().paused += nap;
        }
    }

    /// What the source does not tell about itself: `load`, `free memory`.
    pub fn unknown(&self) -> Vec<&'static str> {
        self.state().unknown.iter().copied().collect()
    }

    /// Says once that something cannot be read, since we do not pause for it then.
    fn note_unknown(&self, load: Option<&Load>) {
        let load = load.copied().unwrap_or_default();
        for (what, missing) in [
            ("load", load.per_core.is_none()),
            ("free memory", load.free_memory.is_none()),
        ] {
            if missing && self.state().unknown.insert(what) {
                (self.0.notify)(&format!(
                    "the source does not tell its {what}, so there is no pause for it; \
                     only the limits of each query protect it"
                ));
            }
        }
    }

    /// Slows down so that no more than the configured bytes per second are read.
    /// Call it after reading `bytes`.
    pub async fn pay(&self, bytes: u64) -> Result<(), SourceError> {
        let rate = self.0.limits.bytes_per_second.max(1);
        #[allow(clippy::cast_precision_loss)]
        let cost = Duration::from_secs_f64(bytes as f64 / rate as f64);
        let now = Instant::now();
        let until = {
            let mut state = self.state();
            // Time that went by since the last request counts, so that the limit is the
            // speed that is reached.
            let earliest = now.checked_sub(CREDIT).unwrap_or(now);
            let until = state.bytes_until.map_or(now, |at| at.max(earliest)) + cost;
            state.bytes_until = Some(until);
            until
        };
        self.sleep(until.saturating_duration_since(now)).await
    }

    /// Ends early when the operator interrupts.
    pub async fn sleep(&self, time: Duration) -> Result<(), SourceError> {
        let sleep = async {
            tokio::time::sleep(time).await;
            Ok(())
        };
        self.run(sleep).await
    }

    /// Runs one request and drops it when the operator interrupts.
    pub async fn run<T>(
        &self,
        request: impl Future<Output = Result<T, SourceError>>,
    ) -> Result<T, SourceError> {
        tokio::select! {
            biased;
            () = self.0.cancel.cancelled() => Err(SourceError::Cancelled),
            result = request => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_a_busy_source_from_a_quiet_one() {
        let limits = Limits::default();
        let load = |per_core, gigabytes: Option<u64>, merges| {
            let load = Load {
                per_core,
                free_memory: gigabytes.map(|size| size << 30),
                merges,
            };
            load.too_high(&limits).is_some()
        };
        assert!(!load(Some(0.9), Some(4), 3));
        assert!(!load(None, None, 0));
        assert!(load(Some(1.1), Some(4), 0));
        assert!(load(Some(0.1), Some(4), 21));
        assert!(load(Some(0.1), Some(2), 0));
    }

    #[tokio::test]
    async fn reading_keeps_to_the_speed_limit() {
        let limits = Limits {
            bytes_per_second: 1000,
            ..Limits::default()
        };
        let gate = Gate::new(limits, CancellationToken::new(), |_| {});
        let start = Instant::now();
        gate.pay(100).await.unwrap();
        gate.pay(100).await.unwrap();
        assert!(start.elapsed() >= Duration::from_millis(200));
    }

    #[tokio::test]
    async fn an_interrupt_ends_waiting() {
        let cancel = CancellationToken::new();
        let gate = Gate::new(Limits::default(), cancel.clone(), |_| {});
        cancel.cancel();
        assert!(matches!(gate.wait().await, Err(SourceError::Cancelled)));
        assert!(matches!(
            gate.pay(1 << 40).await,
            Err(SourceError::Cancelled)
        ));
    }
}
