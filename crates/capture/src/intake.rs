//! Limits for requests that are being received.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::sync::Semaphore;

/// Events in one request. SDKs send at most a few thousand.
pub const MAX_EVENTS: usize = 100_000;

/// Held by every request, for its headers and small buffers.
const REQUEST_BYTES: usize = 8 * 1024;

/// Above this size, or if the body needs decoding, the work leaves the async threads.
pub const INLINE_BYTES: usize = 256 * 1024;

#[derive(Clone)]
pub struct Settings {
    /// Memory that all requests together may use for bodies, decoded or not, and for
    /// records that are not stored yet. Over it, requests get 503.
    pub in_flight_bytes: usize,
    /// Longest pause of a client that is sending its body.
    pub idle_timeout: Duration,
    /// Longest time for a whole body. posthog-js gives up after 60 s.
    pub body_timeout: Duration,
    pub clock: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            in_flight_bytes: 256 * 1024 * 1024,
            idle_timeout: Duration::from_secs(30),
            body_timeout: Duration::from_secs(120),
            clock: Arc::new(Utc::now),
        }
    }
}

/// Shared by all requests.
pub struct Intake {
    pub settings: Settings,
    pub budget: Arc<Budget>,
    /// Keeps decoding from using every thread of the blocking pool.
    pub cpu: Semaphore,
}

impl Intake {
    pub fn new(settings: Settings) -> Self {
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get().max(2));
        Self {
            budget: Arc::new(Budget::new(settings.in_flight_bytes)),
            settings,
            cpu: Semaphore::new(threads),
        }
    }

    pub fn now(&self) -> DateTime<Utc> {
        (self.settings.clock)()
    }

    pub fn admit(&self) -> Result<Hold, Busy> {
        self.budget.hold(REQUEST_BYTES)
    }
}

/// Too much memory is in use by other requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy;

#[derive(Debug)]
pub struct Budget {
    used: AtomicUsize,
    max: usize,
}

impl Budget {
    pub fn new(max: usize) -> Self {
        Self {
            used: AtomicUsize::new(0),
            max,
        }
    }

    #[cfg(test)]
    pub fn used(&self) -> usize {
        self.used.load(Ordering::Relaxed)
    }

    pub fn hold(self: &Arc<Self>, bytes: usize) -> Result<Hold, Busy> {
        let mut hold = Hold {
            budget: Arc::clone(self),
            bytes: 0,
        };
        hold.grow(bytes)?;
        Ok(hold)
    }
}

/// A part of the budget, given back when dropped.
#[derive(Debug)]
pub struct Hold {
    budget: Arc<Budget>,
    bytes: usize,
}

impl Hold {
    /// Never waits: a request that waits keeps what it already has.
    pub fn grow(&mut self, bytes: usize) -> Result<(), Busy> {
        let max = self.budget.max;
        let fits = |used: usize| used.checked_add(bytes).filter(|&sum| sum <= max);
        let used = &self.budget.used;
        used.try_update(Ordering::Relaxed, Ordering::Relaxed, fits)
            .map_err(|_| Busy)?;
        self.bytes += bytes;
        Ok(())
    }

    pub fn shrink_to(&mut self, bytes: usize) {
        let less = self.bytes.saturating_sub(bytes);
        self.budget.used.fetch_sub(less, Ordering::Relaxed);
        self.bytes -= less;
    }

    /// An empty hold on the same budget.
    pub fn another(&self) -> Self {
        Self {
            budget: Arc::clone(&self.budget),
            bytes: 0,
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.shrink_to(0);
    }
}
