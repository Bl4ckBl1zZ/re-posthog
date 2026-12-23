//! Lets a few queries run at a time, and gives people turns.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use app_core::ids::{TeamId, UserId};
use app_core::query::Waits;
use tokio::sync::oneshot;
use tokio::time::Instant;

/// Queries that wait. Five people with 20 tiles each are 100, or more, since a tile can
/// have several queries.
const WAITING: usize = 1000;
/// The bytes of SQL and parameters of all that wait.
const WAITING_BYTES: usize = 32_000_000;
/// One person cannot fill the queue.
const SHARE: usize = 2;
/// Someone of whom nothing runs gets an extra place after this time, or the slow queries
/// of one person would hold up everyone.
const PASSES: Duration = Duration::from_secs(3);

/// Who takes turns: a person, or a project for work that nobody waits for.
pub(crate) type Who = (TeamId, Option<UserId>);

tokio::task_local! {
    /// The name that a client gave its request, to ask later whether it waits.
    pub(crate) static TICKET: String;
}

/// What a query needs besides a place.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Need {
    /// No other query runs next to it.
    pub alone: bool,
    /// It may take minutes. Only one of these runs at a time, so that there is always
    /// a place for the others.
    pub is_long: bool,
}

pub(crate) struct Queue {
    all: usize,
    state: Arc<Mutex<State>>,
}

struct State {
    free: usize,
    has_long: bool,
    has_alone: bool,
    /// Whether the extra place is taken. There is one.
    has_extra: bool,
    /// How many queries of each one run.
    running: HashMap<Who, usize>,
    is_stopped: bool,
    /// Those with queries that wait. The first one is next, and then goes to the end.
    turns: VecDeque<(Who, VecDeque<Waiting>)>,
}

struct Waiting {
    since: Instant,
    slots: usize,
    bytes: usize,
    need: Need,
    ticket: Option<String>,
    sender: oneshot::Sender<Slot>,
}

impl State {
    /// Whether it has to wait until the long query ends, and others may pass it.
    /// One that runs alone would otherwise hold up everyone for so long.
    fn is_held(&self, one: &Waiting) -> bool {
        self.has_long && (one.need.is_long || one.need.alone)
    }

    /// The turn, the place and the slots of the one that is next. Those that wait for the
    /// end of a long query keep their place.
    fn next(&self) -> Option<(usize, usize, usize)> {
        let of = |(turn, (_, waiting)): (usize, &(Who, VecDeque<Waiting>))| {
            let place = waiting.iter().position(|one| !self.is_held(one))?;
            Some((turn, place, waiting[place].slots))
        };
        let is_alone =
            |(turn, place, _): (usize, usize, usize)| self.turns[turn].1[place].need.alone;
        let first = self.turns.iter().enumerate().find_map(of)?;
        if is_alone(first) {
            return Some(first);
        }
        // Who has nothing running goes before those who have.
        let idle = self.turns.iter().enumerate();
        let mut idle = idle.filter(|(_, (who, _))| !self.running.contains_key(who));
        let idle = idle.find_map(|one| of(one).filter(|one| !is_alone(*one)));
        idle.or(Some(first))
    }

    /// The turn and the place of the one that gets the extra place.
    fn extra(&self) -> Option<(usize, usize)> {
        if self.has_extra || self.has_alone {
            return None;
        }
        self.turns
            .iter()
            .enumerate()
            .find_map(|(turn, (who, waiting))| {
                if who.1.is_none() || self.running.contains_key(who) {
                    return None;
                }
                let passes = |one: &Waiting| {
                    !one.need.alone && !one.need.is_long && one.since.elapsed() >= PASSES
                };
                Some((turn, waiting.iter().position(passes)?))
            })
    }
}

/// The right to run one query. Dropping it lets the next one run.
pub(crate) struct Slot {
    state: Option<Arc<Mutex<State>>>,
    who: Who,
    slots: usize,
    need: Need,
    is_extra: bool,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts those that are next, as far as there is room.
fn go_on(shared: &Arc<Mutex<State>>) {
    let mut state = lock(shared);
    for (_, waiting) in &mut state.turns {
        waiting.retain(|one| !one.sender.is_closed());
    }
    state.turns.retain(|(_, waiting)| !waiting.is_empty());
    loop {
        let next = state.next();
        let Some((mut turn, mut place, mut slots)) = next else {
            return;
        };
        let is_alone = state.turns[turn].1[place].need.alone;
        let is_extra = slots > state.free;
        if is_alone && (is_extra || state.has_extra) {
            // Nobody passes it, or it would wait for ever.
            return;
        }
        if is_extra {
            let Some(extra) = state.extra() else {
                return;
            };
            (turn, place) = extra;
            slots = 0;
        }
        let Some((who, mut waiting)) = state.turns.remove(turn) else {
            return;
        };
        let Some(one) = waiting.remove(place) else {
            return;
        };
        let slot = Slot {
            state: Some(shared.clone()),
            who,
            slots,
            need: one.need,
            is_extra,
        };
        match one.sender.send(slot) {
            Ok(()) => {
                state.free -= slots;
                state.has_long |= one.need.is_long;
                state.has_alone |= one.need.alone;
                state.has_extra |= is_extra;
                *state.running.entry(who).or_default() += 1;
                if !waiting.is_empty() {
                    state.turns.push_back((who, waiting));
                }
            }
            // It gave up just now. The next one of the same person has the turn.
            Err(mut slot) => {
                // Dropping it here would lock again.
                slot.state = None;
                if !waiting.is_empty() {
                    state.turns.insert(turn, (who, waiting));
                }
            }
        }
    }
}

/// When someone gives up, those behind may have been waiting for them.
struct GoOn<'a>(&'a Arc<Mutex<State>>);

impl Drop for GoOn<'_> {
    fn drop(&mut self) {
        go_on(self.0);
    }
}

impl Queue {
    pub(crate) fn new(slots: usize) -> Self {
        let state = State {
            free: slots,
            has_long: false,
            has_alone: false,
            has_extra: false,
            running: HashMap::new(),
            is_stopped: false,
            turns: VecDeque::new(),
        };
        Self {
            all: slots,
            state: Arc::new(Mutex::new(state)),
        }
    }

    /// `None` if too many wait already, or if it takes longer than `patience`. `bytes`
    /// is the size of the query.
    pub(crate) async fn slot(
        &self,
        who: Who,
        bytes: usize,
        need: Need,
        patience: Duration,
    ) -> Option<Slot> {
        // Goes after the receiver, so that a turn that came too late is not lost.
        let _go_on = GoOn(&self.state);
        let turn = {
            let mut state = lock(&self.state);
            for (_, waiting) in &mut state.turns {
                waiting.retain(|one| !one.sender.is_closed());
            }
            state.turns.retain(|(_, waiting)| !waiting.is_empty());
            if state.is_stopped {
                return None;
            }
            let size = |waiting: &VecDeque<Waiting>| {
                let bytes: usize = waiting.iter().map(|one| one.bytes).sum();
                (waiting.len(), bytes)
            };
            let sizes = state.turns.iter().map(|(_, waiting)| size(waiting));
            let all = sizes.fold((0, 0), |all, one| (all.0 + one.0, all.1 + one.1));
            let own = state.turns.iter().position(|(other, _)| *other == who);
            let of_own = own.map_or((0, 0), |own| size(&state.turns[own].1));
            let is_full = |(count, held): (usize, usize), share: usize| {
                count >= WAITING / share || held + bytes > WAITING_BYTES / share
            };
            if is_full(all, 1) || is_full(of_own, SHARE) {
                return None;
            }
            let own = own.unwrap_or_else(|| {
                state.turns.push_back((who, VecDeque::new()));
                state.turns.len() - 1
            });
            let (sender, turn) = oneshot::channel();
            state.turns[own].1.push_back(Waiting {
                since: Instant::now(),
                slots: if need.alone { self.all } else { 1 },
                bytes,
                need,
                ticket: TICKET.try_with(String::clone).ok(),
                sender,
            });
            turn
        };
        go_on(&self.state);
        let turn = async {
            tokio::pin!(turn);
            if let Ok(slot) = tokio::time::timeout(PASSES, &mut turn).await {
                return slot.ok();
            }
            go_on(&self.state);
            turn.await.ok()
        };
        tokio::time::timeout(patience, turn).await.ok()?
    }

    /// Ends all that wait. Those that run go on.
    pub(crate) fn stop(&self) {
        let mut state = lock(&self.state);
        state.is_stopped = true;
        state.turns.clear();
    }

    /// Whether a query of this person's request waits. `None` if all of them run.
    pub(crate) fn waits(&self, who: Who, ticket: &str) -> Option<Waits> {
        let state = lock(&self.state);
        let (_, waiting) = state.turns.iter().find(|(other, _)| *other == who)?;
        let mut own = waiting
            .iter()
            .filter(|one| one.ticket.as_deref() == Some(ticket) && !one.sender.is_closed())
            .peekable();
        own.peek()?;
        match own.all(|one| state.is_held(one)) {
            true => Some(Waits::ForLong),
            false => Some(Waits::ForTurn),
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let Some(shared) = self.state.take() else {
            return;
        };
        let mut state = lock(&shared);
        state.free += self.slots;
        state.has_long &= !self.need.is_long;
        state.has_alone &= !self.need.alone;
        state.has_extra &= !self.is_extra;
        if let Some(count) = state.running.get_mut(&self.who) {
            *count -= 1;
            if *count == 0 {
                state.running.remove(&self.who);
            }
        }
        drop(state);
        go_on(&shared);
    }
}

#[cfg(test)]
mod tests {
    use std::task::Poll;

    use super::*;

    const LONG: Duration = Duration::from_secs(5);
    const ALONE: Need = Need {
        alone: true,
        is_long: false,
    };
    const SLOW: Need = Need {
        alone: false,
        is_long: true,
    };

    fn who(team: i64, user: i64) -> Who {
        (TeamId(team), Some(UserId(user)))
    }

    #[tokio::test]
    async fn people_take_turns() {
        let queue = Arc::new(Queue::new(1));
        let first = queue.slot(who(1, 1), 1, Need::default(), LONG).await;
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut tasks = Vec::new();
        for user in [1, 1, 1, 2, 2, 3] {
            let (queue, order) = (queue.clone(), order.clone());
            tasks.push(tokio::spawn(async move {
                let slot = queue.slot(who(1, user), 1, Need::default(), LONG).await;
                order.lock().unwrap().push(user);
                drop(slot);
            }));
            tokio::task::yield_now().await;
        }
        // One that gives up is passed over.
        let soon = Duration::from_millis(5);
        assert!(
            queue
                .slot(who(2, 1), 1, Need::default(), soon)
                .await
                .is_none()
        );
        drop(first);
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(*order.lock().unwrap(), [1, 2, 3, 1, 2, 1]);
        let free = queue
            .slot(who(1, 1), 1, Need::default(), Duration::ZERO)
            .await;
        assert!(free.is_some());
    }

    #[tokio::test]
    async fn a_free_place_is_for_someone_who_has_none() {
        let queue = Queue::new(2);
        let normal = |user| Box::pin(queue.slot(who(1, user), 1, Need::default(), LONG));
        let (first, _second) = (normal(1).await, normal(1).await);
        let (mut own, mut other) = (normal(1), normal(2));
        assert!(futures::poll!(&mut own).is_pending());
        assert!(futures::poll!(&mut other).is_pending());
        drop(first);
        assert!(futures::poll!(&mut own).is_pending());
        let Poll::Ready(Some(slot)) = futures::poll!(&mut other) else {
            panic!("the first one took another place");
        };
        drop(slot);
        assert!(own.await.is_some());
    }

    #[tokio::test]
    async fn the_queue_has_an_end() {
        let queue = Queue::new(1);
        let _first = queue.slot(who(1, 1), 1, Need::default(), LONG).await;
        let mut waiting: Vec<_> = (0..WAITING / SHARE)
            .map(|_| Box::pin(queue.slot(who(1, 1), 1, Need::default(), LONG)))
            .collect();
        for one in &mut waiting {
            assert!(futures::poll!(one).is_pending());
        }
        assert!(
            queue
                .slot(who(1, 1), 1, Need::default(), LONG)
                .await
                .is_none()
        );
        // Others still get in, and those that leave make room.
        let mut other = Box::pin(queue.slot(who(1, 2), 1, Need::default(), LONG));
        assert!(futures::poll!(&mut other).is_pending());
        waiting.pop();
        let mut again = Box::pin(queue.slot(who(1, 1), 1, Need::default(), LONG));
        assert!(futures::poll!(&mut again).is_pending());
        // Large ones fill it sooner.
        assert!(
            queue
                .slot(who(1, 3), WAITING_BYTES, Need::default(), LONG)
                .await
                .is_none()
        );
    }

    #[tokio::test]
    async fn one_that_runs_alone_waits_for_all_and_holds_up_the_rest() {
        let queue = Queue::new(2);
        let first = queue.slot(who(1, 1), 1, Need::default(), LONG).await;
        let mut alone = Box::pin(queue.slot(who(1, 1), 1, ALONE, LONG));
        assert!(futures::poll!(&mut alone).is_pending());
        let mut later = Box::pin(queue.slot(who(1, 2), 1, Need::default(), LONG));
        assert!(futures::poll!(&mut later).is_pending());
        drop(first);
        let futures::future::Either::Left((Some(slot), _)) =
            futures::future::select(&mut alone, &mut later).await
        else {
            panic!("the other one was first");
        };
        assert!(futures::poll!(&mut later).is_pending());
        drop(slot);
        let _later = later.await.unwrap();
        // If it gives up, those behind it go on.
        let mut alone = Box::pin(queue.slot(who(1, 1), 1, ALONE, LONG));
        assert!(futures::poll!(&mut alone).is_pending());
        let mut last = Box::pin(queue.slot(who(1, 2), 1, Need::default(), LONG));
        assert!(futures::poll!(&mut last).is_pending());
        drop(alone);
        assert!(last.await.is_some());
    }

    #[tokio::test]
    async fn one_long_query_at_a_time_and_nobody_waits_behind_it() {
        let queue = Queue::new(2);
        let long = queue.slot(who(1, 1), 1, SLOW, LONG).await;
        assert!(long.is_some());
        let mut second = Box::pin(TICKET.scope("b".into(), queue.slot(who(1, 1), 1, SLOW, LONG)));
        assert!(futures::poll!(&mut second).is_pending());
        // Nor may one that wants all places keep the free one from others.
        let mut alone = Box::pin(queue.slot(who(1, 2), 1, ALONE, LONG));
        assert!(futures::poll!(&mut alone).is_pending());
        // Later ones of the same person and of others pass them.
        for user in [1, 2, 3, 1] {
            let normal = queue.slot(who(1, user), 1, Need::default(), Duration::ZERO);
            assert!(normal.await.is_some());
        }
        assert_eq!(queue.waits(who(1, 1), "b"), Some(Waits::ForLong));
        assert_eq!(queue.waits(who(1, 1), "a"), None);
        assert_eq!(queue.waits(who(1, 2), "b"), None);
        // With both places taken, a normal one waits for its turn.
        let normal = queue.slot(who(1, 3), 1, Need::default(), LONG).await;
        let mut later =
            Box::pin(TICKET.scope("c".into(), queue.slot(who(1, 3), 1, Need::default(), LONG)));
        assert!(futures::poll!(&mut later).is_pending());
        assert_eq!(queue.waits(who(1, 3), "c"), Some(Waits::ForTurn));
        drop(normal);
        drop(later.await);
        drop(alone);
        drop(long);
        let second = second.await;
        assert!(second.is_some());
        // One that gives up leaves nothing behind.
        let mut third = Box::pin(queue.slot(who(1, 2), 1, SLOW, LONG));
        assert!(futures::poll!(&mut third).is_pending());
        drop(third);
        drop(second);
        assert!(queue.slot(who(1, 3), 1, SLOW, LONG).await.is_some());
        assert!(queue.slot(who(1, 3), 1, ALONE, LONG).await.is_some());
    }

    #[tokio::test]
    async fn a_stopping_server_ends_what_waits() {
        let queue = Queue::new(1);
        let running = queue.slot(who(1, 1), 1, Need::default(), LONG).await;
        let mut normal = Box::pin(queue.slot(who(1, 2), 1, Need::default(), LONG));
        let mut long = Box::pin(queue.slot(who(1, 3), 1, SLOW, LONG));
        assert!(futures::poll!(&mut normal).is_pending());
        assert!(futures::poll!(&mut long).is_pending());
        queue.stop();
        assert!(matches!(futures::poll!(normal), Poll::Ready(None)));
        assert!(matches!(futures::poll!(long), Poll::Ready(None)));
        drop(running);
        let late = queue.slot(who(1, 1), 1, Need::default(), LONG);
        assert!(late.await.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn the_slow_queries_of_one_person_do_not_hold_up_others() {
        let queue = Queue::new(2);
        let normal = |user| Box::pin(queue.slot(who(1, user), 1, Need::default(), LONG * 60));
        let _slow = (normal(1).await, normal(1).await);
        let mut own = normal(1);
        assert!(futures::poll!(&mut own).is_pending());
        let start = Instant::now();
        let (mut other, mut third) = (normal(2), normal(3));
        assert!(futures::poll!(&mut other).is_pending());
        assert!(futures::poll!(&mut third).is_pending());
        let extra = other.await;
        assert!(extra.is_some());
        assert_eq!(start.elapsed().as_secs(), PASSES.as_secs());
        // There is one such place, and not for those who have something running.
        let mut again = normal(2);
        tokio::time::sleep(PASSES * 2).await;
        for one in [&mut own, &mut third, &mut again] {
            assert!(futures::poll!(one).is_pending());
        }
        drop(extra);
        let extra = third.await;
        assert!(extra.is_some());
        assert!(futures::poll!(&mut own).is_pending());
        assert!(futures::poll!(&mut again).is_pending());
        drop(extra);
        tokio::time::sleep(PASSES).await;
        assert!(matches!(futures::poll!(&mut again), Poll::Ready(Some(_))));
        assert!(futures::poll!(&mut own).is_pending());
    }

    /// One that needs all memory neither runs next to an extra one nor waits for ever.
    #[tokio::test(start_paused = true)]
    async fn nobody_passes_one_that_runs_alone() {
        let queue = Queue::new(1);
        let slow = queue.slot(who(1, 1), 1, Need::default(), LONG).await;
        let extra = queue.slot(who(1, 2), 1, Need::default(), LONG).await;
        assert!(slow.is_some() && extra.is_some());
        let mut alone = Box::pin(queue.slot(who(1, 1), 1, ALONE, LONG * 60));
        assert!(futures::poll!(&mut alone).is_pending());
        drop(slow);
        assert!(futures::poll!(&mut alone).is_pending());
        drop(extra);
        let Poll::Ready(Some(slot)) = futures::poll!(&mut alone) else {
            panic!("it had to wait");
        };
        let mut later = Box::pin(queue.slot(who(1, 3), 1, Need::default(), LONG * 60));
        assert!(futures::poll!(&mut later).is_pending());
        tokio::time::sleep(PASSES * 2).await;
        assert!(futures::poll!(&mut later).is_pending());
        drop(slot);
        assert!(later.await.is_some());
    }

    /// Each time one of many normal queries ends, others are there already.
    #[tokio::test]
    async fn a_stream_of_others_does_not_starve_one_that_runs_alone() {
        let queue = Queue::new(2);
        let long = queue.slot(who(1, 1), 1, SLOW, LONG).await;
        let mut alone = Box::pin(queue.slot(who(1, 2), 1, ALONE, LONG));
        assert!(futures::poll!(&mut alone).is_pending());
        // They pass as long as the long query runs.
        let mut running = queue.slot(who(1, 3), 1, Need::default(), LONG).await;
        let mut stream = VecDeque::new();
        for user in 4..24 {
            let mut next = Box::pin(queue.slot(who(1, user), 1, Need::default(), LONG));
            assert!(futures::poll!(&mut next).is_pending());
            stream.push_back(next);
        }
        drop(running.take());
        let second = stream.pop_front().unwrap().await;
        assert!(second.is_some());
        // Then only the one that runs already ends before it.
        drop(long);
        assert!(futures::poll!(&mut alone).is_pending());
        assert!(futures::poll!(&mut stream[0]).is_pending());
        drop(second);
        let slot = futures::poll!(&mut alone);
        let Poll::Ready(Some(slot)) = slot else {
            panic!("someone passed");
        };
        for next in &mut stream {
            assert!(futures::poll!(next).is_pending());
        }
        drop(slot);
        for next in stream {
            assert!(next.await.is_some());
        }
    }
}
