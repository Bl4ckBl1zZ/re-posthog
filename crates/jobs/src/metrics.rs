//! Counters of one worker since it started.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct KindMetrics {
    pub started: u64,
    pub done: u64,
    /// Failed attempts that are tried again.
    pub retried: u64,
    /// Jobs given up, cancelled, or left to a newer one with the same key.
    pub failed: u64,
    /// Attempts stopped by a shutdown or by losing the database.
    pub released: u64,
    /// Attempts whose result was dropped because the lease had ended.
    pub lost: u64,
    /// Also counted as retried or failed.
    pub panicked: u64,
    /// Running time of all ended attempts.
    pub busy: Duration,
}

impl KindMetrics {
    pub fn running(&self) -> u64 {
        self.started - self.done - self.retried - self.failed - self.released - self.lost
    }
}

#[derive(Debug, Default)]
pub struct Metrics {
    kinds: Mutex<BTreeMap<&'static str, KindMetrics>>,
}

impl Metrics {
    pub fn snapshot(&self) -> BTreeMap<&'static str, KindMetrics> {
        let kinds = self.kinds.lock().unwrap_or_else(PoisonError::into_inner);
        kinds.clone()
    }

    pub(crate) fn update(&self, kind: &'static str, change: impl FnOnce(&mut KindMetrics)) {
        let mut kinds = self.kinds.lock().unwrap_or_else(PoisonError::into_inner);
        change(kinds.entry(kind).or_default());
    }

    /// In the text format of Prometheus.
    pub fn prometheus(&self) -> String {
        let kinds = self.snapshot();
        let mut text = String::from("# TYPE jobs_running gauge\n");
        for (kind, metrics) in &kinds {
            let _ = writeln!(
                text,
                "jobs_running{{kind=\"{kind}\"}} {}",
                metrics.running()
            );
        }
        text += "# TYPE jobs_attempts_total counter\n";
        for (kind, metrics) in &kinds {
            for (result, count) in [
                ("done", metrics.done),
                ("retried", metrics.retried),
                ("failed", metrics.failed),
                ("released", metrics.released),
                ("lost", metrics.lost),
            ] {
                let _ = writeln!(
                    text,
                    "jobs_attempts_total{{kind=\"{kind}\",result=\"{result}\"}} {count}"
                );
            }
        }
        text += "# TYPE jobs_panics_total counter\n";
        for (kind, metrics) in &kinds {
            let _ = writeln!(
                text,
                "jobs_panics_total{{kind=\"{kind}\"}} {}",
                metrics.panicked
            );
        }
        text += "# TYPE jobs_busy_seconds_total counter\n";
        for (kind, metrics) in &kinds {
            let busy = metrics.busy.as_secs_f64();
            let _ = writeln!(text, "jobs_busy_seconds_total{{kind=\"{kind}\"}} {busy}");
        }
        text
    }
}
