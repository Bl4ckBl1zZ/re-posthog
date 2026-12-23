//! Limits for requests that are being received.
//!
//! Every request counts the memory it really uses. While a body arrives that is only
//! what the client has sent: it is unpacked later, when the request gets a turn (see
//! `store::compute`), so slow clients cost little. The larger a request, the less of
//! the budget it can use, so that small ones, which are nearly all, get in. A request
//! that alone needs more than large ones may have together gets [`Refused::Never`],
//! since trying again does not help.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::sync::Semaphore;

/// Events in one request. SDKs send at most a few thousand.
pub const MAX_EVENTS: usize = 100_000;

/// Held by every request, for its headers and small buffers.
const REQUEST_BYTES: usize = 8 * 1024;

/// Most requests use less than this, also compressed ones: a decoder counts as 64 or
/// 96 KiB. The last eighth of the budget is only for them.
pub const TINY_BYTES: usize = 128 * 1024;

/// A request that uses more memory than this is a large one.
const SMALL_BYTES: usize = 1024 * 1024;

/// Above this size, sent or unpacked, a request waits for a turn and leaves the async
/// threads. Larger bodies also need a [`Place`].
pub const INLINE_BYTES: usize = 256 * 1024;

/// The large requests that are unpacked and parsed at the same time share these. Each
/// takes at least a quarter, so there are never more than 4 of them: not the number of
/// cores, as small servers must cope with it.
pub const TURNS: u32 = 16;

#[derive(Clone)]
pub struct Settings {
    /// Memory that all requests together may use for bodies, decoded or not, and for
    /// records that are not stored yet. Over it, requests get 503.
    pub in_flight_bytes: usize,
    /// Another budget than one of that size.
    pub budget: Option<Arc<Budget>>,
    /// 16 permits for unpacking and parsing large or wrapped bodies. A request takes 4
    /// or more, by the memory that it will probably need.
    pub decoding: Arc<Semaphore>,
    /// Longest pause of a client that is sending its body.
    pub idle_timeout: Duration,
    /// Longest time for a whole body. posthog-js gives up after 60 s.
    pub body_timeout: Duration,
    pub clock: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
}

impl Settings {
    /// With the budget that the whole server has.
    pub fn shared() -> Self {
        Self::with(crate::arriving::shared())
    }

    /// With a part of that, so that these requests never keep events out.
    pub fn part(bytes: usize) -> Self {
        Self::with(crate::arriving::part(bytes))
    }

    fn with(budget: Arc<Budget>) -> Self {
        Self {
            budget: Some(budget),
            ..Self::default()
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            in_flight_bytes: 256 * 1024 * 1024,
            budget: None,
            decoding: Arc::new(Semaphore::new(TURNS as usize)),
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
            budget: settings
                .budget
                .clone()
                .unwrap_or_else(|| Arc::new(Budget::new(settings.in_flight_bytes))),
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
    /// Sizes of the bodies with a [`Place`].
    expected: AtomicUsize,
    max: usize,
    /// All that is used here is used there too.
    whole: Option<Arc<Budget>>,
}

impl Budget {
    pub fn new(max: usize) -> Self {
        Self {
            used: AtomicUsize::new(0),
            expected: AtomicUsize::new(0),
            max,
            whole: None,
        }
    }

    /// Up to `max` of `whole`, and only while that has a quarter left for others. Tiny
    /// requests can use half of that quarter.
    pub fn part(whole: Arc<Self>, max: usize) -> Self {
        Self {
            whole: Some(whole),
            ..Self::new(max)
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

    /// The part of that for bodies that arrive or wait.
    fn arriving(&self) -> usize {
        self.large() / 8 * 5
    }

    /// The rest, for those that have a turn.
    pub fn working(&self) -> usize {
        self.large() - self.arriving()
    }

    /// Whether requests that hardly make progress should make room.
    pub fn is_tight(&self) -> bool {
        self.uses_more_than(self.max / 2) || self.whole.as_ref().is_some_and(|all| all.is_tight())
    }

    /// Whether requests will be refused soon.
    pub fn is_full(&self) -> bool {
        let is_full = self.uses_more_than(self.max / 8 * 5);
        is_full || self.whole.as_ref().is_some_and(|all| all.is_full())
    }

    fn uses_more_than(&self, bytes: usize) -> bool {
        self.used.load(Ordering::Relaxed) > bytes
    }

    fn take(&self, bytes: usize, limit: usize) -> Result<(), Refused> {
        add(&self.used, bytes, limit)?;
        // What may use all of a part is a tiny request, and gets a little more of the whole.
        let of_whole = |whole: &Self| match limit == self.max {
            true => whole.max - whole.max / 8,
            false => whole.large(),
        };
        if let Some(whole) = &self.whole
            && let Err(refused) = add(&whole.used, bytes, of_whole(whole))
        {
            self.used.fetch_sub(bytes, Ordering::Relaxed);
            return Err(refused);
        }
        Ok(())
    }

    fn give_back(&self, bytes: usize) {
        self.used.fetch_sub(bytes, Ordering::Relaxed);
        if let Some(whole) = &self.whole {
            whole.used.fetch_sub(bytes, Ordering::Relaxed);
        }
    }

    /// For a request that has nothing yet.
    pub fn open(self: &Arc<Self>) -> Hold {
        Hold {
            budget: Arc::clone(self),
            request: Arc::default(),
            bytes: 0,
        }
    }

    /// The first hold of a request.
    pub fn hold(self: &Arc<Self>, bytes: usize) -> Result<Hold, Refused> {
        let mut hold = self.open();
        hold.grow(bytes)?;
        Ok(hold)
    }

    /// For a request of which a part has arrived, and that has this size in all.
    /// Without it, many large uploads would all start, and all fail half-way.
    pub fn place(self: &Arc<Self>, body: usize) -> Result<Place, Refused> {
        // Even the largest request gets in when there are few others.
        let bytes = body.min(self.arriving());
        add(&self.expected, bytes, self.arriving())?;
        let budget = Arc::clone(self);
        Ok(Place { budget, bytes })
    }
}

fn add(sum: &AtomicUsize, bytes: usize, max: usize) -> Result<(), Refused> {
    let fits = |old: usize| old.checked_add(bytes).filter(|&new| new <= max);
    let result = sum.try_update(Ordering::Relaxed, Ordering::Relaxed, fits);
    result.map(|_| ()).map_err(|_| Refused::Busy)
}

/// The announced size of a body, given back when dropped. Only for requests that make progress: see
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
        let limit = match self.request.load(Ordering::Relaxed) {
            ..=TINY_BYTES => max,
            total if total <= SMALL_BYTES => max - max / 8,
            _ => large,
        };
        let result = self.budget.take(bytes, limit);
        match result {
            Ok(()) => self.bytes += bytes,
            Err(_) => _ = self.request.fetch_sub(bytes, Ordering::Relaxed),
        }
        result
    }

    pub fn shrink_to(&mut self, bytes: usize) {
        let less = self.bytes.saturating_sub(bytes);
        self.budget.give_back(less);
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
    fn smaller_requests_have_shares_of_their_own() {
        const KIB: usize = 1024;
        let budget = Arc::new(Budget::new(16 * MIB));
        let mut large = budget.hold(8 * MIB).unwrap();
        let mut second = large.another();
        assert_eq!(second.grow(5 * MIB), Err(Refused::Never(12 * MIB)));
        second.grow(4 * MIB).unwrap();
        assert_eq!(budget.hold(2 * MIB).unwrap_err(), Refused::Busy);
        let small: Vec<_> = (0..2).map(|_| budget.hold(MIB).unwrap()).collect();
        assert_eq!(budget.hold(129 * KIB).unwrap_err(), Refused::Busy);
        let tiny: Vec<_> = (0..16).map(|_| budget.hold(128 * KIB).unwrap()).collect();
        assert_eq!(budget.hold(1).unwrap_err(), Refused::Busy);
        drop((small, tiny));
        large.shrink_to(MIB);
        budget.hold(2 * MIB).unwrap();
        drop((large, second));
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn parts_leave_room_for_events() {
        let whole = Arc::new(Budget::new(16 * MIB));
        let parts: Vec<_> = (0..3)
            .map(|_| Arc::new(Budget::part(whole.clone(), 6 * MIB)))
            .collect();
        let mut holds = vec![];
        for part in &parts {
            while let Ok(hold) = part.hold(MIB / 4) {
                holds.push(hold);
            }
        }
        assert_eq!(whole.used(), 12 * MIB, "not 15");
        holds.push(parts[2].hold(MIB / 8).expect("a tiny one gets in"));
        assert!(parts.iter().all(|part| part.is_full()));
        whole.hold(MIB).unwrap();
        drop(holds);
        assert_eq!((whole.used(), parts[0].used()), (0, 0));
    }

    #[test]
    fn places_are_for_what_arrives() {
        let budget = Arc::new(Budget::new(32 * MIB));
        let all = budget.place(usize::MAX).unwrap();
        assert_eq!(budget.place(1).unwrap_err(), Refused::Busy);
        drop(all);
        let mut places: Vec<_> = (0..3).map(|_| budget.place(5 * MIB).unwrap()).collect();
        assert_eq!(budget.place(MIB).unwrap_err(), Refused::Busy);
        budget.hold(8 * MIB).expect("a place takes no memory");
        places.pop();
        budget.place(MIB).unwrap();
        drop(places);
        assert_eq!(budget.expected.load(Ordering::Relaxed), 0);
    }
}
