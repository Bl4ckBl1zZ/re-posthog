//! One budget for everything that is still on its way to this server.
//!
//! Strangers may send to many addresses, and each kind of request had a limit of its own,
//! so together they could use more memory than the server has. Now all count against
//! [`shared`]: events, recordings, logs, AI, flags and the API. What a connection costs
//! besides is limited in `app_api::connections`. When it gets short, whoever is slowest goes first, see
//! [`Pace`].

use std::collections::HashMap;
use std::future::Future as _;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use http_body::{Frame, SizeHint};
use tokio::time::{Instant, Sleep, sleep};

use crate::intake::{Budget, Hold, TINY_BYTES};

const MIB: usize = 1024 * 1024;
/// The app has 768 MB in deploy/compose.yml, and needs about 100 of it when nobody asks.
const TOTAL: usize = 192 * MIB;
/// For flags and the API together.
const OTHERS: usize = 64 * MIB;

static SHARED: LazyLock<Arc<Budget>> = LazyLock::new(|| Arc::new(Budget::new(TOTAL)));
static API: LazyLock<Arc<Budget>> = LazyLock::new(|| part(OTHERS));

/// For events and recordings, which can use all of it.
pub fn shared() -> Arc<Budget> {
    Arc::clone(&SHARED)
}

/// A part with a limit of its own. All parts together leave some of the whole to events.
pub fn part(bytes: usize) -> Arc<Budget> {
    Arc::new(Budget::part(shared(), bytes))
}

/// A small request that finds no memory waits this long for it. By then the slowest have
/// made room.
pub(crate) const TINY_TIME: Duration = Duration::from_secs(4);
/// The same for flags and the API. posthog-node waits 3 s for an answer.
const FLAGS_TIME: Duration = Duration::from_secs(2);
/// How often a request that waits for its client is looked at.
pub(crate) const LOOK: Duration = Duration::from_secs(1);
/// While memory is short, a body must bring this many bytes in this time: 2 KiB/s, less
/// than the slowest phones do. Otherwise clients that send nothing, or a byte now and
/// then, could keep the memory for minutes.
const PACE_TIME: Duration = Duration::from_secs(5);
const PACE_BYTES: usize = 10 * 1024;
/// And when there is hardly any left, it must not stop for this long.
const PAUSE: Duration = Duration::from_secs(2);

/// A small body has this long before any of that. It takes little memory, phones can have
/// bad connections, and browsers send some events only once.
const SMALL_TIME: Duration = Duration::from_secs(10);
/// What a beacon of a browser can have.
const SMALL: usize = TINY_BYTES / 2;

/// How fast a client sends.
pub struct Pace {
    started: Instant,
    /// Size of the body, if the client has told it.
    announced: Option<usize>,
    total: usize,
    /// When something came the last time.
    last: Instant,
    /// Since when it is measured, and what was there then.
    since: (Instant, usize),
}

impl Pace {
    pub fn new(now: Instant, announced: Option<usize>) -> Self {
        Self {
            started: now,
            announced,
            total: 0,
            last: now,
            since: (now, 0),
        }
    }

    pub fn add(&mut self, bytes: usize, now: Instant) {
        self.total += bytes;
        self.last = now;
    }

    /// This server had something else to do. The client is not slower for it.
    pub fn skip(&mut self, time: Duration) {
        self.started += time;
        self.last += time;
        self.since.0 += time;
    }

    pub fn last(&self) -> Instant {
        self.last
    }

    pub fn is_small(&self) -> bool {
        self.announced.unwrap_or(self.total) <= SMALL
    }

    pub fn is_complete(&self) -> bool {
        self.announced.is_some_and(|size| self.total >= size)
    }

    /// Whether it should make room for others. Only if they need it.
    pub fn is_too_slow(&mut self, budget: &Budget, now: Instant) -> bool {
        if self.is_complete() || self.is_small() && now < self.started + SMALL_TIME {
            return false;
        }
        if budget.is_full() && now >= self.last + PAUSE {
            return true;
        }
        if now < self.since.0 + PACE_TIME {
            return false;
        }
        let is_slow = self.total - self.since.1 < PACE_BYTES && budget.is_tight();
        self.since = (now, self.total);
        is_slow
    }
}

/// Why a body broke off: the server needs the memory. The client can send it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the server is busy")]
pub struct Busy;

impl Busy {
    pub fn is_in(error: &axum::Error) -> bool {
        let mut next: Option<&(dyn std::error::Error + 'static)> = Some(error);
        while let Some(error) = next {
            if error.is::<Self>() {
                return true;
            }
            next = error.source();
        }
        false
    }
}

/// What each address has on its way.
static SHARES: LazyLock<Mutex<HashMap<IpAddr, usize>>> = LazyLock::new(Mutex::default);

/// What one address has on its way. None for addresses that are near: if the server
/// does not know its proxy, all clients have that one.
struct Share {
    address: IpAddr,
    bytes: usize,
}

impl Share {
    /// Fails if memory is short, the address has a quarter of all, and this is not a small
    /// body: an address can be that of a whole office, or of a proxy that is not known.
    fn add(&mut self, bytes: usize) -> Result<(), Busy> {
        let mut shares = SHARES.lock().unwrap_or_else(PoisonError::into_inner);
        let share = shares.entry(self.address).or_default();
        *share += bytes;
        self.bytes += bytes;
        if self.bytes > SMALL && *share > TOTAL / 4 && SHARED.is_tight() {
            return Err(Busy);
        }
        Ok(())
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let mut shares = SHARES.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(share) = shares.get_mut(&self.address) {
            *share = share.saturating_sub(self.bytes);
            if *share == 0 {
                shares.remove(&self.address);
            }
        }
    }
}

/// How the reading of a body ended.
#[derive(Clone, Default)]
pub struct Outcome(Arc<AtomicU8>);

const READ: u8 = 1;
const REFUSED: u8 = 2;

impl Outcome {
    /// To its end. If not, the connection ends after the answer.
    pub fn is_read(&self) -> bool {
        self.0.load(Ordering::Relaxed) == READ
    }

    /// It broke off with [`Busy`].
    pub fn is_refused(&self) -> bool {
        self.0.load(Ordering::Relaxed) == REFUSED
    }
}

/// Who counts a body against the budget.
#[derive(Debug, Clone, Copy)]
pub enum Counted {
    /// Its handler, with [`crate::Uploads`] and the like.
    Elsewhere,
    /// Nobody, as it is not kept in memory. It must not pause for this long.
    Never(Duration),
    /// This does. The same pause.
    Here(Duration),
}

/// A body that counts for its sender, and against the budget.
pub struct Arriving {
    inner: Body,
    outcome: Outcome,
    share: Option<Share>,
    limits: Option<Limits>,
}

struct Limits {
    hold: Option<Hold>,
    pace: Pace,
    timer: Pin<Box<Sleep>>,
    idle: Duration,
    /// Of a small request, for which there is no memory yet, and until when it waits.
    kept: Option<(Bytes, Instant)>,
}

impl Arriving {
    pub fn body(inner: Body, address: Option<IpAddr>, counted: Counted) -> (Body, Outcome) {
        let address = address.filter(|address| !app_core::network::is_near(*address));
        let size = inner.size_hint().exact();
        let size = size.and_then(|size| usize::try_from(size).ok());
        let limits = |idle, hold| Limits {
            hold,
            pace: Pace::new(Instant::now(), size),
            timer: Box::pin(sleep(LOOK)),
            idle,
            kept: None,
        };
        let outcome = Outcome::default();
        let body = Self {
            inner,
            outcome: outcome.clone(),
            share: address.map(|address| Share { address, bytes: 0 }),
            limits: match counted {
                Counted::Elsewhere => None,
                Counted::Never(idle) => Some(limits(idle, None)),
                Counted::Here(idle) => Some(limits(idle, Some(API.open()))),
            },
        };
        (Body::new(body), outcome)
    }

    fn count(&mut self, bytes: usize) -> Result<(), Busy> {
        if let Some(share) = &mut self.share {
            share.add(bytes)?;
        }
        if let Some(limits) = &mut self.limits {
            limits.pace.add(bytes, Instant::now());
        }
        Ok(())
    }

    /// Gives the bytes on when there is memory for them. SDKs ask for flags only once, so a
    /// small request waits for it, as those with events do.
    fn give(&mut self, data: Bytes, context: &mut Context<'_>) -> Poll<Result<Bytes, Busy>> {
        let Some(limits) = &mut self.limits else {
            return Poll::Ready(Ok(data));
        };
        let Some(hold) = &mut limits.hold else {
            return Poll::Ready(Ok(data));
        };
        if hold.grow(data.len()).is_ok() {
            if let Some((_, until)) = limits.kept.take() {
                let since = until - FLAGS_TIME;
                limits.pace.skip(Instant::now() - since);
            }
            // As it is, a few bytes keep the whole buffer of the connection.
            return Poll::Ready(Ok(Bytes::copy_from_slice(&data)));
        }
        let now = Instant::now();
        let until = limits
            .kept
            .take()
            .map_or(now + FLAGS_TIME, |(_, until)| until);
        if !limits.pace.is_small() || now >= until {
            return Poll::Ready(Err(Busy));
        }
        limits.kept = Some((data, until));
        limits.timer.as_mut().reset(now + Duration::from_millis(50));
        // For the timer to know whom to wake.
        let _ = limits.timer.as_mut().poll(context);
        Poll::Pending
    }

    fn refuse(&self) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        self.outcome.0.store(REFUSED, Ordering::Relaxed);
        Poll::Ready(Some(Err(axum::Error::new(Busy))))
    }
}

impl HttpBody for Arriving {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let this = &mut *self;
        if let Some((data, _)) = this.limits.as_ref().and_then(|limits| limits.kept.clone()) {
            return match ready!(this.give(data, context)) {
                Ok(data) => Poll::Ready(Some(Ok(Frame::data(data)))),
                Err(Busy) => this.refuse(),
            };
        }
        loop {
            match Pin::new(&mut this.inner).poll_frame(context) {
                Poll::Ready(Some(Ok(frame))) => {
                    let data = match frame.into_data() {
                        Ok(data) => data,
                        Err(trailers) => return Poll::Ready(Some(Ok(trailers))),
                    };
                    if this.count(data.len()).is_err() {
                        return this.refuse();
                    }
                    if this.inner.is_end_stream() {
                        this.outcome.0.store(READ, Ordering::Relaxed);
                    }
                    return match ready!(this.give(data, context)) {
                        Ok(data) => Poll::Ready(Some(Ok(Frame::data(data)))),
                        Err(Busy) => this.refuse(),
                    };
                }
                Poll::Ready(end) => {
                    if end.is_none() {
                        this.outcome.0.store(READ, Ordering::Relaxed);
                    }
                    return Poll::Ready(end);
                }
                Poll::Pending => {}
            }
            let Some(limits) = &mut this.limits else {
                return Poll::Pending;
            };
            ready!(limits.timer.as_mut().poll(context));
            let now = Instant::now();
            let is_slow = limits.hold.is_some() && limits.pace.is_too_slow(&API, now);
            if is_slow || now >= limits.pace.last() + limits.idle {
                return this.refuse();
            }
            limits.timer.as_mut().reset(now + LOOK);
        }
    }

    fn is_end_stream(&self) -> bool {
        let is_kept = |limits: &Limits| limits.kept.is_some();
        self.inner.is_end_stream() && !self.limits.as_ref().is_some_and(is_kept)
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use futures::StreamExt as _;

    use super::*;

    const KIB: usize = 1024;

    #[tokio::test(start_paused = true)]
    async fn the_slowest_make_room() {
        let budget = Arc::new(Budget::new(MIB));
        let start = Instant::now();
        let mut silent = Pace::new(start, Some(MIB));
        let mut phone = Pace::new(start, Some(MIB));
        let mut small = Pace::new(start + Duration::from_secs(15), Some(3 * KIB));
        let mut whole = Pace::new(start, Some(KIB));
        whole.add(KIB, start);
        let after = |seconds| start + Duration::from_secs(seconds);
        for second in 1..=10 {
            phone.add(2 * KIB, after(second));
            assert!(
                !silent.is_too_slow(&budget, after(second)),
                "nobody needs it"
            );
            assert!(!phone.is_too_slow(&budget, after(second)));
        }
        let half = budget.hold(100 * KIB).unwrap();
        let more: Vec<_> = (0..5).map(|_| budget.hold(100 * KIB).unwrap()).collect();
        for second in 11..=20 {
            phone.add(2 * KIB, after(second));
            assert!(
                !phone.is_too_slow(&budget, after(second)),
                "2 KiB/s is enough"
            );
        }
        assert!(silent.is_too_slow(&budget, after(20)));
        let rest = budget.hold(100 * KIB).unwrap();
        assert!(!phone.is_too_slow(&budget, after(21)));
        assert!(
            phone.is_too_slow(&budget, after(22)),
            "a pause, and it is full"
        );
        assert!(!whole.is_too_slow(&budget, after(22)), "it is here");
        assert!(!small.is_too_slow(&budget, after(24)), "it has more time");
        small.skip(Duration::from_secs(4));
        assert!(
            !small.is_too_slow(&budget, after(28)),
            "that was not the client"
        );
        assert!(small.is_too_slow(&budget, after(30)));
        drop((half, more, rest));
    }

    #[test]
    fn one_address_gets_a_quarter() {
        let share = |last: u8| Share {
            address: [203, 0, 113, last].into(),
            bytes: 0,
        };
        let mut greedy = share(1);
        greedy.add(TOTAL / 2).expect("there is enough");
        let mut beacon = share(1);
        let holds: Vec<_> = (0..100).map(|_| SHARED.hold(MIB).unwrap()).collect();
        assert_eq!(greedy.add(1), Err(Busy));
        share(2).add(TOTAL / 8).unwrap();
        beacon.add(SMALL).expect("small ones always get in");
        drop(beacon);
        drop((greedy, holds));
        assert!(SHARES.lock().unwrap().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn bodies_that_stop_end() {
        let silent = || {
            let first = futures::stream::iter([Ok::<_, std::io::Error>(Bytes::from("a"))]);
            Body::from_stream(first.chain(futures::stream::pending()))
        };
        let idle = Duration::from_secs(60);
        for counted in [Counted::Here(idle), Counted::Never(idle)] {
            let start = Instant::now();
            let (body, outcome) = Arriving::body(silent(), None, counted);
            let error = axum::body::to_bytes(body, 100).await.unwrap_err();
            assert!(Busy::is_in(&error) && outcome.is_refused());
            assert_eq!(start.elapsed().as_secs(), 60);
        }
        // A small one waits for memory, a large one does not.
        let all = API.hold(OTHERS / 4 * 3).unwrap();
        let more: Vec<_> = std::iter::from_fn(|| API.hold(64 * KIB).ok()).collect();
        for (bytes, waits) in [(1000, 2), (100_000, 0)] {
            let start = Instant::now();
            let body = Body::from(vec![0; bytes]);
            let (body, outcome) = Arriving::body(body, None, Counted::Here(idle));
            axum::body::to_bytes(body, bytes).await.unwrap_err();
            assert!(outcome.is_refused());
            assert_eq!(start.elapsed().as_secs(), waits);
        }
        let (body, _) = Arriving::body(Body::from("small"), None, Counted::Here(idle));
        let small = tokio::spawn(axum::body::to_bytes(body, 100));
        sleep(Duration::from_secs(1)).await;
        drop((all, more));
        assert_eq!(small.await.unwrap().unwrap(), "small");
        let (body, outcome) = Arriving::body(Body::from("all"), None, Counted::Here(idle));
        assert_eq!(axum::body::to_bytes(body, 100).await.unwrap(), "all");
        assert!(outcome.is_read() && !outcome.is_refused());
    }
}
