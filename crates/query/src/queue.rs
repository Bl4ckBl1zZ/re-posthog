//! Lets a few queries run at a time, and gives projects turns.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use app_core::ids::TeamId;
use tokio::sync::oneshot;

/// Queries that wait. Each holds up to half a megabyte of SQL.
const WAITING: usize = 100;
const WAITING_PER_TEAM: usize = 50;

pub(crate) struct Queue(Arc<Mutex<State>>);

struct State {
    free: usize,
    /// Teams with queries that wait. The first one is next, and then goes to the end.
    turns: VecDeque<(TeamId, VecDeque<oneshot::Sender<Slot>>)>,
}

/// The right to run one query. Dropping it lets the next one run.
pub(crate) struct Slot(Option<Arc<Mutex<State>>>);

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Queue {
    pub(crate) fn new(slots: usize) -> Self {
        let turns = VecDeque::new();
        Self(Arc::new(Mutex::new(State { free: slots, turns })))
    }

    /// `None` if too many wait already, or if it takes longer than `patience`.
    pub(crate) async fn slot(&self, team: TeamId, patience: Duration) -> Option<Slot> {
        let turn = {
            let mut state = lock(&self.0);
            // A slot is only free when nobody waits.
            if state.free > 0 {
                state.free -= 1;
                return Some(Slot(Some(self.0.clone())));
            }
            for (_, waiting) in &mut state.turns {
                waiting.retain(|sender| !sender.is_closed());
            }
            state.turns.retain(|(_, waiting)| !waiting.is_empty());
            let all: usize = state.turns.iter().map(|(_, waiting)| waiting.len()).sum();
            let own = state.turns.iter().position(|(other, _)| *other == team);
            let own = own.unwrap_or_else(|| {
                state.turns.push_back((team, VecDeque::new()));
                state.turns.len() - 1
            });
            let own = &mut state.turns[own].1;
            if all >= WAITING || own.len() >= WAITING_PER_TEAM {
                return None;
            }
            let (sender, turn) = oneshot::channel();
            own.push_back(sender);
            turn
        };
        tokio::time::timeout(patience, turn).await.ok()?.ok()
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let Some(shared) = self.0.take() else { return };
        let mut state = lock(&shared);
        while let Some((team, mut waiting)) = state.turns.pop_front() {
            let next = waiting.pop_front();
            if !waiting.is_empty() {
                state.turns.push_back((team, waiting));
            }
            let Some(next) = next else { continue };
            match next.send(Slot(Some(shared.clone()))) {
                Ok(()) => return,
                // It gave up. Its slot must not come back here.
                Err(mut slot) => slot.0 = None,
            }
        }
        state.free += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn teams_take_turns() {
        let queue = Arc::new(Queue::new(1));
        let first = queue.slot(TeamId(1), LONG).await;
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut tasks = Vec::new();
        for team in [1, 1, 1, 2, 2, 3] {
            let (queue, order) = (queue.clone(), order.clone());
            tasks.push(tokio::spawn(async move {
                let slot = queue.slot(TeamId(team), LONG).await;
                order.lock().unwrap().push(team);
                drop(slot);
            }));
            tokio::task::yield_now().await;
        }
        // One that gives up is passed over.
        let gone = queue.slot(TeamId(4), Duration::from_millis(5)).await;
        assert!(gone.is_none());
        drop(first);
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(*order.lock().unwrap(), [1, 2, 3, 1, 2, 1]);
        assert!(queue.slot(TeamId(1), Duration::ZERO).await.is_some());
    }

    #[tokio::test]
    async fn the_queue_has_an_end() {
        let queue = Queue::new(1);
        let _first = queue.slot(TeamId(1), LONG).await;
        let mut waiting: Vec<_> = (0..WAITING_PER_TEAM)
            .map(|_| Box::pin(queue.slot(TeamId(1), LONG)))
            .collect();
        for one in &mut waiting {
            assert!(futures::poll!(one).is_pending());
        }
        assert!(queue.slot(TeamId(1), LONG).await.is_none());
        // Other teams still get in, and those that leave make room.
        assert!(futures::poll!(Box::pin(queue.slot(TeamId(2), LONG))).is_pending());
        waiting.pop();
        assert!(futures::poll!(Box::pin(queue.slot(TeamId(1), LONG))).is_pending());
    }
}
