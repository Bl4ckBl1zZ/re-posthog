//! Events for the live view. Kept in memory only; slow readers miss some.

use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::{OwnedSemaphorePermit, Semaphore, broadcast};
use uuid::Uuid;

use crate::ids::TeamId;

#[derive(Debug, Clone)]
pub struct LiveEvent {
    pub team_id: TeamId,
    pub uuid: Uuid,
    pub event: Arc<str>,
    pub distinct_id: Arc<str>,
    pub timestamp: chrono::DateTime<chrono::Utc>,
    pub properties: Arc<str>,
}

/// A reader can be this many events of its team behind.
const ROOM: usize = 256;
/// Bytes of the events that wait for readers, of all teams and of one. What does not
/// fit is left out of the live view.
const MOST: usize = 32 << 20;
const MOST_OF_TEAM: usize = 8 << 20;
/// An event can have 12 MB, and each open page makes a text of its own from it. A
/// larger one is shown without its properties.
const MOST_OF_EVENT: usize = 1 << 20;
const TOO_LARGE: &str = r#"{"$too_large_for_live_view":true}"#;
/// About what an event needs besides its texts.
const OVERHEAD: usize = 256;

struct Channel {
    events: broadcast::Sender<Waiting>,
    room: Arc<Semaphore>,
}

/// Each team has a channel of its own, so that a busy one does not push out the events
/// of another. Only teams with readers have one. An event is freed when all readers have
/// it, or are gone.
#[derive(Clone)]
pub struct LiveEvents(Arc<Inner>);

struct Inner {
    channels: Mutex<HashMap<TeamId, Channel>>,
    room: Arc<Semaphore>,
}

/// An event with its place in the memory for all of them.
#[derive(Clone)]
pub struct Waiting(Arc<(LiveEvent, [OwnedSemaphorePermit; 2])>);

impl Deref for Waiting {
    type Target = LiveEvent;

    fn deref(&self) -> &LiveEvent {
        &self.0.0
    }
}

impl Default for LiveEvents {
    fn default() -> Self {
        Self(Arc::new(Inner {
            channels: Mutex::default(),
            room: Arc::new(Semaphore::new(MOST)),
        }))
    }
}

impl LiveEvents {
    fn channels(&self) -> MutexGuard<'_, HashMap<TeamId, Channel>> {
        let channels = self.0.channels.lock();
        channels.unwrap_or_else(PoisonError::into_inner)
    }

    /// The teams that somebody looks at. Nobody needs the events of the others.
    pub fn watched(&self) -> HashSet<TeamId> {
        let mut channels = self.channels();
        channels.retain(|_, channel| channel.events.receiver_count() > 0);
        channels.keys().copied().collect()
    }

    /// Takes the memory for an event, before it is sent. `None` if nobody looks or if
    /// there is no room.
    pub fn hold(&self, mut event: LiveEvent) -> Option<Waiting> {
        if event.properties.len() > MOST_OF_EVENT {
            event.properties = TOO_LARGE.into();
        }
        let size = event.properties.len() + event.event.len() + event.distinct_id.len();
        let size = u32::try_from(size + OVERHEAD).ok()?;
        let room = {
            let channels = self.channels();
            let channel = channels.get(&event.team_id)?;
            (channel.events.receiver_count() > 0).then(|| channel.room.clone())?
        };
        let own = room.try_acquire_many_owned(size).ok()?;
        let all = self.0.room.clone().try_acquire_many_owned(size).ok()?;
        Some(Waiting(Arc::new((event, [own, all]))))
    }

    /// Never waits.
    pub fn send(&self, event: Waiting) {
        if let Some(channel) = self.channels().get(&event.team_id) {
            // An error only means that nobody listens any more.
            let _ = channel.events.send(event);
        }
    }

    pub fn subscribe(&self, team: TeamId) -> broadcast::Receiver<Waiting> {
        let mut channels = self.channels();
        let channel = channels.entry(team).or_insert_with(|| Channel {
            events: broadcast::channel(ROOM).0,
            room: Arc::new(Semaphore::new(MOST_OF_TEAM)),
        });
        channel.events.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(team: i64, bytes: usize) -> LiveEvent {
        LiveEvent {
            team_id: TeamId(team),
            uuid: Uuid::nil(),
            event: "a".into(),
            distinct_id: "d".into(),
            timestamp: chrono::DateTime::UNIX_EPOCH,
            properties: "x".repeat(bytes).into(),
        }
    }

    impl LiveEvents {
        fn pass(&self, event: LiveEvent) -> bool {
            self.hold(event).map(|event| self.send(event)).is_some()
        }
        fn used(&self) -> usize {
            MOST - self.0.room.available_permits()
        }
    }

    #[test]
    fn a_busy_team_does_not_push_out_the_events_of_another() {
        let live = LiveEvents::default();
        let (mut quiet, busy) = (live.subscribe(TeamId(1)), live.subscribe(TeamId(2)));
        assert!(live.pass(event(1, 9)));
        for _ in 0..2 * ROOM {
            live.pass(event(2, 9));
        }
        assert!(!live.pass(event(3, 9)), "nobody looks at it");
        assert_eq!(quiet.try_recv().unwrap().team_id, TeamId(1));
        assert!(quiet.try_recv().is_err());
        drop((quiet, busy));
        assert!(live.watched().is_empty());
    }

    #[test]
    fn large_events_do_not_fill_the_memory() {
        let live = LiveEvents::default();
        assert!(!live.pass(event(1, MOST_OF_EVENT)), "nobody looks at it");
        let mut readers: Vec<_> = (1..=9).map(|team| live.subscribe(TeamId(team))).collect();
        for team in 1..=9 {
            for _ in 0..20 {
                live.pass(event(team, MOST_OF_EVENT));
            }
            let most = MOST.min(team as usize * MOST_OF_TEAM);
            assert!(live.used() <= most, "{} of {team}", live.used());
        }
        assert!(live.used() > MOST - 2 * MOST_OF_EVENT, "{}", live.used());
        let first = readers[0].try_recv().unwrap();
        assert_eq!(first.properties.len(), MOST_OF_EVENT);
        let before = live.used();
        drop(first);
        assert!(live.used() <= before - MOST_OF_EVENT, "a reader has it");
        assert!(live.pass(event(1, MOST_OF_EVENT)), "there is room again");
        drop(readers);
        assert_eq!(live.used(), 0, "the last readers are gone");
        assert!(!live.pass(event(1, 9)));
    }

    #[test]
    fn the_largest_events_show_without_their_properties() {
        let live = LiveEvents::default();
        let mut reader = live.subscribe(TeamId(1));
        assert!(live.pass(event(1, 12 << 20)));
        assert_eq!(&*reader.try_recv().unwrap().properties, TOO_LARGE);
    }
}
