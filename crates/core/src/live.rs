//! Events for the live view. Kept in memory only; slow readers miss some.

use std::sync::Arc;

use tokio::sync::broadcast;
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

#[derive(Clone)]
pub struct LiveEvents(broadcast::Sender<LiveEvent>);

impl Default for LiveEvents {
    fn default() -> Self {
        Self(broadcast::channel(256).0)
    }
}

impl LiveEvents {
    /// Lets the sender skip the work when nobody looks.
    pub fn has_readers(&self) -> bool {
        self.0.receiver_count() > 0
    }

    /// Never waits.
    pub fn send(&self, event: LiveEvent) {
        // An error only means that nobody listens.
        let _ = self.0.send(event);
    }

    /// Has the events of all teams: the reader must filter by team.
    pub fn subscribe(&self) -> broadcast::Receiver<LiveEvent> {
        self.0.subscribe()
    }
}
