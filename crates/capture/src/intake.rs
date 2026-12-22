//! Limits for requests that are being received.
//!
//! Every request counts the memory it really uses. Large requests can use three
//! quarters of the budget, so that small ones, which are nearly all, always get in.
//! A request that alone needs more than the large ones may have together gets
//! [`Refused::Never`], since trying again does not help.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::sync::Semaphore;

/// Events in one request. SDKs send at most a few thousand.
pub const MAX_EVENTS: usize = 100_000;

/// Held by every request, for its headers and small buffers.
const REQUEST_BYTES: usize = 8 * 1024;

/// A request that uses more memory than this is a large one.
const SMALL_BYTES: usize = 1024 * 1024;

/// Above this size, or if the body needs decoding, the work leaves the async threads.
/// Bodies above it need a [`Place`].
pub const INLINE_BYTES: usize = 256 * 1024;

/// Not the number of cores: small servers must cope with it.
pub const DECODERS: u32 = 4;

/// How much memory a request probably needs for each byte of its body, which is often
/// compressed.
const EXPECTED_FACTOR: usize = 8;

#[derive(Clone)]
pub struct Settings {
    /// Memory that all requests together may use for bodies, decoded or not, and for
    /// records that are not stored yet. Over it, requests get 503.
    pub in_flight_bytes: usize,
    /// How many large or wrapped bodies are decoded and parsed at once. Each uses a
    /// thread, and some memory that is not counted. The largest bodies need 4 permits.
    pub decoding: Arc<Semaphore>,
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
            decoding: Arc::new(Semaphore::new(DECODERS as usize)),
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
}

impl Intake {
    pub fn new(settings: Settings) -> Self {
        Self {
            budget: Arc::new(Budget::new(settings.in_flight_bytes)),
            settings,
        }
    }

    pub fn now(&self) -> DateTime<Utc> {
        (self.settings.clock)()
    }

    pub fn admit(&self) -> Result<Hold, Refused> {
        self.budget.hold(REQUEST_BYTES)
    }
}

/// There is not enough memory for a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Other requests use it.
    Busy,
    /// It needs more than this many bytes, which it never gets.
    Never(usize),
}

#[derive(Debug)]
pub struct Budget {
    used: AtomicUsize,
    /// What the requests with a [`Place`] will probably need.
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

    /// For all large requests together.
    fn large(&self) -> usize {
        self.max / 4 * 3
    }

    /// The first hold of a request.
    pub fn hold(self: &Arc<Self>, bytes: usize) -> Result<Hold, Refused> {
        let mut hold = Hold {
            budget: Arc::clone(self),
            request: Arc::default(),
            bytes: 0,
        };
        hold.grow(bytes)?;
        Ok(hold)
    }

    /// For a request of which a part has arrived, and that has this size in all.
    /// Without it, many large requests would all start, and all fail half-way.
    pub fn place(self: &Arc<Self>, body: usize) -> Result<Place, Refused> {
        // Even the largest request gets in when there are few others.
        let bytes = body.saturating_mul(EXPECTED_FACTOR).min(self.large() / 3);
        add(&self.expected, bytes, self.large())?;
        let budget = Arc::clone(self);
        Ok(Place { budget, bytes })
    }
}

fn add(sum: &AtomicUsize, bytes: usize, max: usize) -> Result<(), Refused> {
    let fits = |old: usize| old.checked_add(bytes).filter(|&new| new <= max);
    let result = sum.try_update(Ordering::Relaxed, Ordering::Relaxed, fits);
    result.map(|_| ()).map_err(|_| Refused::Busy)
}

/// An estimate, given back when dropped. Only for requests that make progress: see
/// `body::PLACE_TIME`.
#[derive(Debug)]
pub struct Place {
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
    /// All holds of the request.
    request: Arc<AtomicUsize>,
    bytes: usize,
}

impl Hold {
    /// Never waits: a request that waits keeps what it already has.
    pub fn grow(&mut self, bytes: usize) -> Result<(), Refused> {
        let (large, max) = (self.budget.large(), self.budget.max);
        add(&self.request, bytes, large).map_err(|_| Refused::Never(large))?;
        let is_small = self.request.load(Ordering::Relaxed) <= SMALL_BYTES;
        let limit = if is_small { max } else { large };
        let result = add(&self.budget.used, bytes, limit);
        match result {
            Ok(()) => self.bytes += bytes,
            Err(_) => _ = self.request.fetch_sub(bytes, Ordering::Relaxed),
        }
        result
    }

    pub fn shrink_to(&mut self, bytes: usize) {
        let less = self.bytes.saturating_sub(bytes);
        self.budget.used.fetch_sub(less, Ordering::Relaxed);
        self.request.fetch_sub(less, Ordering::Relaxed);
        self.bytes -= less;
    }

    /// An empty hold of the same request.
    pub fn another(&self) -> Self {
        Self {
            budget: Arc::clone(&self.budget),
            request: Arc::clone(&self.request),
            bytes: 0,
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

    const MIB: usize = 1024 * 1024;

    #[test]
    fn small_requests_have_a_share_of_their_own() {
        let budget = Arc::new(Budget::new(16 * MIB));
        let mut large = budget.hold(8 * MIB).unwrap();
        let mut second = large.another();
        assert_eq!(second.grow(5 * MIB), Err(Refused::Never(12 * MIB)));
        second.grow(4 * MIB).unwrap();
        assert_eq!(budget.hold(2 * MIB).unwrap_err(), Refused::Busy);
        let small: Vec<_> = (0..4).map(|_| budget.hold(MIB).unwrap()).collect();
        assert_eq!(budget.hold(1).unwrap_err(), Refused::Busy);
        large.shrink_to(MIB);
        budget.hold(2 * MIB).unwrap();
        drop((large, second, small));
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn places_are_for_a_few_large_requests() {
        let budget = Arc::new(Budget::new(16 * MIB));
        let mut places: Vec<_> = (0..3).map(|_| budget.place(usize::MAX).unwrap()).collect();
        assert_eq!(budget.place(MIB).unwrap_err(), Refused::Busy);
        budget.hold(4 * MIB).expect("an estimate takes no memory");
        places.pop();
        budget.place(MIB / 2).unwrap();
        drop(places);
        assert_eq!(budget.expected.load(Ordering::Relaxed), 0);
    }
}
