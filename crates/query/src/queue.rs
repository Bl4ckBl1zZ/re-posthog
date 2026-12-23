//! Lets a few queries run at a time, and gives people turns.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use app_core::ids::{TeamId, UserId};
use tokio::sync::oneshot;

/// Queries that wait. Five people with 20 tiles each are 100, or more, since a tile can
/// have several queries.
const WAITING: usize = 1000;
/// The bytes of SQL and parameters of all that wait.
const WAITING_BYTES: usize = 32_000_000;
/// One person cannot fill the queue.
const SHARE: usize = 2;

/// Who takes turns: a person, or a project for work that nobody waits for.
pub(crate) type Who = (TeamId, Option<UserId>);

pub(crate) struct Queue {
    all: usize,
    state: Arc<Mutex<State>>,
}

struct State {
    free: usize,
    /// Those with queries that wait. The first one is next, and then goes to the end.
    turns: VecDeque<(Who, VecDeque<Waiting>)>,
}

struct Waiting {
    slots: usize,
    bytes: usize,
    sender: oneshot::Sender<Slot>,
}

/// The right to run one query. Dropping it lets the next one run.
pub(crate) struct Slot {
    state: Option<Arc<Mutex<State>>>,
    slots: usize,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts those that are next, as far as there is room.
fn go_on(shared: &Arc<Mutex<State>>) {
    let mut state = lock(shared);
    while let Some((who, mut waiting)) = state.turns.pop_front() {
        let Some(next) = waiting.pop_front() else {
            continue;
        };
        if next.sender.is_closed() {
            // It gave up. The next one of the same person has the turn.
            state.turns.push_front((who, waiting));
            continue;
        }
        if next.slots > state.free {
            // Nobody passes it, or it would wait for ever.
            waiting.push_front(next);
            state.turns.push_front((who, waiting));
            return;
        }
        let slot = Slot {
            state: Some(shared.clone()),
            slots: next.slots,
        };
        match next.sender.send(slot) {
            Ok(()) => state.free -= next.slots,
            // Dropping it here would lock again.
            Err(mut slot) => slot.state = None,
        }
        if !waiting.is_empty() {
            state.turns.push_back((who, waiting));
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
            turns: VecDeque::new(),
        };
        Self {
            all: slots,
            state: Arc::new(Mutex::new(state)),
        }
    }

    /// `None` if too many wait already, or if it takes longer than `patience`. `bytes`
    /// is the size of the query. With `alone`, no other query runs next to it.
    pub(crate) async fn slot(
        &self,
        who: Who,
        bytes: usize,
        alone: bool,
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
                slots: if alone { self.all } else { 1 },
                bytes,
                sender,
            });
            turn
        };
        go_on(&self.state);
        tokio::time::timeout(patience, turn).await.ok()?.ok()
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let Some(shared) = self.state.take() else {
            return;
        };
        lock(&shared).free += self.slots;
        go_on(&shared);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(5);

    fn who(team: i64, user: i64) -> Who {
        (TeamId(team), Some(UserId(user)))
    }

    #[tokio::test]
    async fn people_take_turns() {
        let queue = Arc::new(Queue::new(1));
        let first = queue.slot(who(1, 1), 1, false, LONG).await;
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut tasks = Vec::new();
        for user in [1, 1, 1, 2, 2, 3] {
            let (queue, order) = (queue.clone(), order.clone());
            tasks.push(tokio::spawn(async move {
                let slot = queue.slot(who(1, user), 1, false, LONG).await;
                order.lock().unwrap().push(user);
                drop(slot);
            }));
            tokio::task::yield_now().await;
        }
        // One that gives up is passed over.
        let soon = Duration::from_millis(5);
        assert!(queue.slot(who(2, 1), 1, false, soon).await.is_none());
        drop(first);
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(*order.lock().unwrap(), [1, 2, 3, 1, 2, 1]);
        let free = queue.slot(who(1, 1), 1, false, Duration::ZERO).await;
        assert!(free.is_some());
    }

    #[tokio::test]
    async fn the_queue_has_an_end() {
        let queue = Queue::new(1);
        let _first = queue.slot(who(1, 1), 1, false, LONG).await;
        let mut waiting: Vec<_> = (0..WAITING / SHARE)
            .map(|_| Box::pin(queue.slot(who(1, 1), 1, false, LONG)))
            .collect();
        for one in &mut waiting {
            assert!(futures::poll!(one).is_pending());
        }
        assert!(queue.slot(who(1, 1), 1, false, LONG).await.is_none());
        // Others still get in, and those that leave make room.
        let mut other = Box::pin(queue.slot(who(1, 2), 1, false, LONG));
        assert!(futures::poll!(&mut other).is_pending());
        waiting.pop();
        let mut again = Box::pin(queue.slot(who(1, 1), 1, false, LONG));
        assert!(futures::poll!(&mut again).is_pending());
        // Large ones fill it sooner.
        assert!(
            queue
                .slot(who(1, 3), WAITING_BYTES, false, LONG)
                .await
                .is_none()
        );
    }

    #[tokio::test]
    async fn one_that_runs_alone_waits_for_all_and_holds_up_the_rest() {
        let queue = Queue::new(2);
        let first = queue.slot(who(1, 1), 1, false, LONG).await;
        let mut alone = Box::pin(queue.slot(who(1, 1), 1, true, LONG));
        assert!(futures::poll!(&mut alone).is_pending());
        let mut later = Box::pin(queue.slot(who(1, 2), 1, false, LONG));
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
        let mut alone = Box::pin(queue.slot(who(1, 1), 1, true, LONG));
        assert!(futures::poll!(&mut alone).is_pending());
        let mut last = Box::pin(queue.slot(who(1, 2), 1, false, LONG));
        assert!(futures::poll!(&mut last).is_pending());
        drop(alone);
        assert!(last.await.is_some());
    }
}
