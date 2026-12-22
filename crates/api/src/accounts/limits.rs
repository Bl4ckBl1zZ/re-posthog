//! Rate limits in memory. They start again when the server restarts.

use std::hash::{BuildHasher as _, Hash, RandomState};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use app_core::error::ApiError;

/// Keys share this many slots, so memory use is fixed and nobody can push a key
/// out by sending others. Two keys in one slot share their limit; which ones is
/// random for each start.
const SLOTS: usize = 1 << 14;

/// Allows `burst` attempts at once, and one more every `interval`.
pub struct Limiter {
    start: Instant,
    random: RandomState,
    /// Per slot, the time in ms until which the past attempts count.
    slots: Box<[AtomicU64]>,
    interval: u64,
    burst: u64,
}

impl Limiter {
    pub fn new(burst: u32, interval: Duration) -> Self {
        Self {
            start: Instant::now(),
            random: RandomState::new(),
            slots: (0..SLOTS).map(|_| AtomicU64::new(0)).collect(),
            interval: interval.as_millis() as u64,
            burst: burst.into(),
        }
    }

    fn slot(&self, key: impl Hash) -> &AtomicU64 {
        &self.slots[self.random.hash_one(key) as usize % SLOTS]
    }

    fn check_at(&self, key: impl Hash, now: u64) -> bool {
        let next = |busy_until: u64| {
            let next = busy_until.max(now) + self.interval;
            (next - now <= self.burst * self.interval).then_some(next)
        };
        let slot = self.slot(key);
        slot.try_update(Ordering::Relaxed, Ordering::Relaxed, next)
            .is_ok()
    }

    /// Counts an attempt.
    pub fn check(&self, key: impl Hash) -> Result<(), ApiError> {
        let now = self.start.elapsed().as_millis() as u64;
        if self.check_at(key, now) {
            Ok(())
        } else {
            Err(ApiError::TooManyRequests)
        }
    }

    /// Takes back one attempt, because it succeeded.
    pub fn refund(&self, key: impl Hash) {
        let lower = |busy_until: u64| Some(busy_until.saturating_sub(self.interval));
        let slot = self.slot(key);
        let _ = slot.try_update(Ordering::Relaxed, Ordering::Relaxed, lower);
    }
}

pub struct Limits {
    /// Password checks of one account, from anywhere.
    pub login_account: Limiter,
    /// Password checks, set-up and invites from one address.
    pub login_address: Limiter,
    pub reset_account: Limiter,
    pub reset_address: Limiter,
    /// Second factors of one user. Only counts who knows the password.
    pub code: Limiter,
    /// Password checks of someone who is signed in.
    pub confirm: Limiter,
    /// Mails that one user can cause.
    pub mail: Limiter,
    /// Slow checks for old API keys, for the whole server.
    pub old_keys: Limiter,
}

impl Limits {
    pub fn new() -> Self {
        let seconds = Duration::from_secs;
        Self {
            login_account: Limiter::new(20, seconds(30)),
            login_address: Limiter::new(50, seconds(5)),
            reset_account: Limiter::new(3, seconds(600)),
            reset_address: Limiter::new(20, seconds(60)),
            code: Limiter::new(10, seconds(300)),
            confirm: Limiter::new(10, seconds(60)),
            mail: Limiter::new(50, seconds(60)),
            old_keys: Limiter::new(50, seconds(1)),
        }
    }
}

/// An IPv6 customer usually has a whole /64.
pub fn network(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(address) => {
            let [a, b, c, d, ..] = address.segments();
            IpAddr::V6(Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
        }
        address => address,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_a_burst_then_one_per_interval() {
        let limiter = Limiter::new(3, Duration::from_secs(1));
        let allowed = |now| limiter.check_at("a", now);
        assert_eq!(
            [0, 0, 0, 0, 999].map(allowed),
            [true, true, true, false, false]
        );
        assert_eq!([1000, 1000].map(allowed), [true, false]);
        limiter.refund("a");
        assert_eq!([1000, 1000].map(allowed), [true, false]);
        assert_eq!([9000; 4].map(allowed), [true, true, true, false]);
    }

    #[test]
    fn many_other_keys_do_not_reset_a_limit() {
        let limiter = Limiter::new(1, Duration::from_secs(1));
        assert!(limiter.check_at("victim", 0));
        for key in 0..100_000 {
            limiter.check_at(key, 0);
        }
        assert!(!limiter.check_at("victim", 0));
    }

    #[test]
    fn addresses_are_grouped_by_customer() {
        let network = |text: &str| network(text.parse().unwrap()).to_string();
        assert_eq!(network("2001:db8:1:2:3:4:5:6"), "2001:db8:1:2::");
        assert_eq!(network("::ffff:192.0.2.1"), "192.0.2.1");
    }
}
