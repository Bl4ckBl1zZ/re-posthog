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

/// How much memory a request probably needs for each byte of its body, which is often
/// compressed.
const EXPECTED_FACTOR: usize = 8;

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

    /// `announced` is the size of the body, if the client tells it.
    pub fn admit(&self, announced: u64) -> Result<Hold, Busy> {
        let mut hold = self.budget.hold(REQUEST_BYTES)?;
        hold.place = Some(self.budget.place(announced)?);
        Ok(hold)
    }
}

/// Too much memory is in use by other requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy;

#[derive(Debug)]
pub struct Budget {
    used: AtomicUsize,
    /// What the admitted requests will probably need.
    expected: AtomicUsize,
    max: usize,
}

impl Budget {
    pub fn new(max: usize) -> Self {
        Self {
            used: AtomicUsize::new(0),
            expected: AtomicUsize::new(0),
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
            place: None,
        };
        hold.grow(bytes)?;
        Ok(hold)
    }

    /// Refuses a request before it is read if those before it will need the memory.
    /// Without this, many large requests would all start, and all fail half-way.
    fn place(self: &Arc<Self>, announced: u64) -> Result<Arc<Place>, Busy> {
        let announced = usize::try_from(announced).unwrap_or(usize::MAX);
        // Even the largest request gets in when there are few others.
        let bytes = announced.saturating_mul(EXPECTED_FACTOR).min(self.max / 4);
        add(&self.expected, bytes, self.max)?;
        let budget = Arc::clone(self);
        Ok(Arc::new(Place { budget, bytes }))
    }
}

fn add(sum: &AtomicUsize, bytes: usize, max: usize) -> Result<(), Busy> {
    let fits = |old: usize| old.checked_add(bytes).filter(|&new| new <= max);
    let result = sum.try_update(Ordering::Relaxed, Ordering::Relaxed, fits);
    result.map(|_| ()).map_err(|_| Busy)
}

/// Kept until the last hold of a request is gone.
#[derive(Debug)]
struct Place {
    budget: Arc<Budget>,
    bytes: usize,
}

impl Drop for Place {
    fn drop(&mut self) {
        let expected = &self.budget.expected;
        expected.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// A part of the budget, given back when dropped.
#[derive(Debug)]
pub struct Hold {
    budget: Arc<Budget>,
    bytes: usize,
    place: Option<Arc<Place>>,
}

impl Hold {
    /// Never waits: a request that waits keeps what it already has.
    pub fn grow(&mut self, bytes: usize) -> Result<(), Busy> {
        add(&self.budget.used, bytes, self.budget.max)?;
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
            place: self.place.clone(),
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.shrink_to(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_requests_get_a_place_first() {
        let settings = Settings {
            in_flight_bytes: 1 << 20,
            ..Settings::default()
        };
        let intake = Intake::new(settings);
        let large = |_| intake.admit(u64::MAX);
        let mut first: Vec<_> = (0..4).map(large).collect::<Result<_, _>>().unwrap();
        assert_eq!(intake.admit(1000).unwrap_err(), Busy);
        // The place belongs to all holds of a request.
        let another = first[0].another();
        first.clear();
        assert_eq!(intake.budget.expected.load(Ordering::Relaxed), 1 << 18);
        drop(another);
        assert_eq!(intake.budget.expected.load(Ordering::Relaxed), 0);
        assert_eq!(intake.budget.used(), 0);
        intake.admit(1000).unwrap();
    }
}
