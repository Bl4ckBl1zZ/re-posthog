//! Rate limits in memory. They start again when the server restarts.

use std::collections::HashSet;
use std::hash::{BuildHasher as _, Hash, RandomState};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use app_core::error::ApiError;
use tokio::sync::{Semaphore, SemaphorePermit};

use super::clock::Clock;

/// Keys share this many slots, so memory use is fixed and nobody can push a key
/// out by sending others. Two keys in one slot share their limit; which ones is
/// random for each start.
const SLOTS: usize = 1 << 14;

/// Allows `burst` attempts at once, and one more every `interval`.
pub struct Limiter {
    clock: Arc<dyn Clock>,
    random: RandomState,
    /// Per slot, the time in ms until which the past attempts count.
    slots: Box<[AtomicU64]>,
    interval: u64,
    burst: u64,
}

impl Limiter {
    pub fn new(clock: &Arc<dyn Clock>, burst: u32, interval: Duration) -> Self {
        Self {
            clock: clock.clone(),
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
        let now = self.clock.now().as_millis() as u64;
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

/// A limit for each client address. An IPv6 customer has at least a /64 and can have
/// a /48, so there is a second, higher limit for the whole /48.
pub struct AddressLimiter {
    narrow: Limiter,
    wide: Limiter,
}

impl AddressLimiter {
    fn new(clock: &Arc<dyn Clock>, burst: u32, interval: Duration) -> Self {
        Self {
            narrow: Limiter::new(clock, burst, interval),
            wide: Limiter::new(clock, burst * 10, interval / 10),
        }
    }

    pub fn check(&self, address: IpAddr) -> Result<(), ApiError> {
        self.narrow.check(network(address, 4))?;
        if address.is_ipv6() {
            self.wide.check(network(address, 3))?;
        }
        Ok(())
    }

    /// Takes back one attempt, because it succeeded.
    pub fn refund(&self, address: IpAddr) {
        self.narrow.refund(network(address, 4));
        if address.is_ipv6() {
            self.wide.refund(network(address, 3));
        }
    }
}

/// What the attempts of all addresses together leave to one more.
#[derive(Debug, PartialEq)]
pub enum Shared {
    Free,
    /// Too many. Refusing would let anyone lock the user out, so the caller decides.
    Busy,
}

/// Limits for an account that anyone can name. Each address has its own.
pub struct AccountLimiter {
    from_address: Limiter,
    from_network: Limiter,
    from_all: Limiter,
}

impl AccountLimiter {
    /// `address` and `all`: how many at once, and the time for one more.
    fn new(clock: &Arc<dyn Clock>, address: (u32, Duration), all: (u32, Duration)) -> Self {
        Self {
            from_address: Limiter::new(clock, address.0, address.1),
            from_network: Limiter::new(clock, address.0 * 2, address.1 / 2),
            from_all: Limiter::new(clock, all.0, all.1),
        }
    }

    /// `account` must be the same for all spellings that Postgres takes as equal.
    pub fn check(&self, account: &str, address: IpAddr) -> Result<Shared, ApiError> {
        self.from_address.check((account, network(address, 4)))?;
        // One customer can have all of a /48.
        if address.is_ipv6() {
            self.from_network.check((account, network(address, 3)))?;
        }
        Ok(match self.from_all.check(account) {
            Ok(()) => Shared::Free,
            Err(_) => Shared::Busy,
        })
    }

    pub fn refund(&self, account: &str, address: IpAddr) {
        self.from_address.refund((account, network(address, 4)));
        if address.is_ipv6() {
            self.from_network.refund((account, network(address, 3)));
        }
        self.from_all.refund(account);
    }
}

pub struct Limits {
    pub login_account: AccountLimiter,
    /// Logins, set-up and invites.
    pub login_address: AddressLimiter,
    pub reset_account: AccountLimiter,
    pub reset_address: AddressLimiter,
    /// Codes of the second factor. Only counts who knows the password or has a link.
    /// All together are many, so that others hardly ever stop the user, but far too few
    /// to find one of a million.
    pub code: AccountLimiter,
    /// Password checks of someone who is signed in, and codes of the set-up.
    pub confirm: Limiter,
    /// Passwords that a signed-in user has changed. Each change ends all links for a new
    /// one, so without a limit a thief could keep the user from getting in again.
    pub changes: Limiter,
    /// Mails that one user can cause.
    pub mail: Limiter,
    /// Of these, to confirm their own address.
    pub confirm_mail: Limiter,
    /// Slow checks for old API keys.
    pub old_keys: AddressLimiter,
    /// Apps that register. Many people can have the same one, which asks from one address.
    pub registrations: AddressLimiter,
    /// Documents of apps that one user can have this server read.
    pub documents: Limiter,
    /// Answers of one user to apps that ask to be connected.
    pub consents: Limiter,
    /// Tokens for apps, of which many ask from the servers of one assistant.
    pub tokens: AddressLimiter,
    /// New tokens for one connected app. Each leaves a row for a month.
    pub refreshes: Limiter,
}

impl Limits {
    pub fn new(clock: &Arc<dyn Clock>) -> Self {
        let seconds = Duration::from_secs;
        Self {
            login_account: AccountLimiter::new(clock, (20, seconds(30)), (100, seconds(5))),
            login_address: AddressLimiter::new(clock, 50, seconds(5)),
            reset_account: AccountLimiter::new(clock, (3, seconds(600)), (10, seconds(300))),
            reset_address: AddressLimiter::new(clock, 20, seconds(60)),
            code: AccountLimiter::new(clock, (10, seconds(60)), (1000, seconds(300))),
            confirm: Limiter::new(clock, 10, seconds(60)),
            changes: Limiter::new(clock, 5, seconds(30 * 60)),
            mail: Limiter::new(clock, 50, seconds(60)),
            confirm_mail: Limiter::new(clock, 3, seconds(600)),
            old_keys: AddressLimiter::new(clock, 10, seconds(10)),
            registrations: AddressLimiter::new(clock, 30, seconds(30)),
            documents: Limiter::new(clock, 10, seconds(30)),
            consents: Limiter::new(clock, 30, seconds(10)),
            tokens: AddressLimiter::new(clock, 300, Duration::from_millis(200)),
            refreshes: Limiter::new(clock, 60, seconds(60)),
        }
    }
}

/// The first `groups` of an IPv6 address, 16 bits each. Others as they are.
fn network(address: IpAddr, groups: usize) -> IpAddr {
    match address {
        IpAddr::V6(address) => {
            let mut segments = address.segments();
            segments[groups..].fill(0);
            IpAddr::V6(Ipv6Addr::from(segments))
        }
        address => address,
    }
}

/// Lets one at a time in for each customer. Whoever sends a lot waits for themselves,
/// not in front of the others. A few may share a place by chance.
pub struct Queues {
    random: RandomState,
    places: Box<[Semaphore]>,
}

impl Queues {
    pub fn new(places: usize) -> Self {
        Self {
            random: RandomState::new(),
            places: (0..places).map(|_| Semaphore::new(1)).collect(),
        }
    }

    pub async fn wait(&self, address: IpAddr) -> Result<SemaphorePermit<'_>, ApiError> {
        let place = self.random.hash_one(network(address, 3)) as usize % self.places.len();
        let permit = self.places[place].acquire().await;
        permit.map_err(ApiError::internal)
    }
}

/// Accounts whose password is being checked, with the address. Checks that wait for
/// each other would show how long one takes, and so whether the account exists.
#[derive(Default)]
pub struct Running(Mutex<HashSet<Place>>);

/// An account and the network of a client.
pub type Place = (String, IpAddr);

pub fn place(account: &str, address: IpAddr) -> Place {
    (account.to_owned(), network(address, 4))
}

pub struct Turn<'a> {
    running: &'a Running,
    place: Place,
}

impl Running {
    /// Fails while another check from there has not been answered.
    pub fn start(&self, place: Place) -> Result<Turn<'_>, ApiError> {
        let mut running = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !running.insert(place.clone()) {
            return Err(ApiError::TooManyRequests);
        }
        Ok(Turn {
            running: self,
            place,
        })
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let running = &self.running.0;
        let mut running = running.lock().unwrap_or_else(PoisonError::into_inner);
        running.remove(&self.place);
    }
}

#[cfg(test)]
mod tests {
    use super::super::clock::RealClock;
    use super::*;

    fn clock() -> Arc<dyn Clock> {
        Arc::new(RealClock(std::time::Instant::now()))
    }

    #[test]
    fn allows_a_burst_then_one_per_interval() {
        let limiter = Limiter::new(&clock(), 3, Duration::from_secs(1));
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
        let limiter = Limiter::new(&clock(), 1, Duration::from_secs(1));
        assert!(limiter.check_at("victim", 0));
        for key in 0..100_000 {
            limiter.check_at(key, 0);
        }
        assert!(!limiter.check_at("victim", 0));
    }

    #[test]
    fn a_customer_cannot_use_many_networks() {
        let limiter = AddressLimiter::new(&clock(), 2, Duration::from_secs(1000));
        let mut allowed = 0;
        // 100 networks of one /48, with 100 addresses each.
        for number in 0..10_000u16 {
            let address = Ipv6Addr::new(0x2001, 0xdb8, 1, number % 100, 0, 0, 0, number);
            allowed += u32::from(limiter.check(address.into()).is_ok());
        }
        assert_eq!(allowed, 20);
        assert!(limiter.check("2001:db8:2::1".parse().unwrap()).is_ok());
        assert!(limiter.check("192.0.2.1".parse().unwrap()).is_ok());
    }
}
