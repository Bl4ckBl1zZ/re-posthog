//! The events of the last while, to leave out what an SDK sends again.
//!
//! Only a shortcut that keeps repeats out of persons, counts and the live view. What
//! arrives later than the window reaches is collapsed by the events table.

use std::collections::HashSet;

use app_core::clickhouse::{self, ClickHouse};
use app_core::ids::TeamId;
use chrono::{DateTime, TimeDelta, Utc};
use siphasher::sip128::{Hasher128, SipHasher24};
use std::hash::Hasher;
use uuid::Uuid;

pub type Key = [u8; 16];

/// The distinct id of all cookieless visitors, before they get their own.
pub const COOKIELESS: &str = "$posthog_cookieless";

/// Hash of the event key. Cookieless events have it with the id that the client sent,
/// because the one they get can change when the client sends again.
pub fn key(
    team: TeamId,
    timestamp: DateTime<Utc>,
    event: &str,
    distinct_id: &str,
    uuid: Uuid,
) -> Key {
    let id = if distinct_id.starts_with("cookieless_") {
        COOKIELESS
    } else {
        distinct_id
    };
    // As toDate in ClickHouse, which has 16 bits for a day.
    let day = timestamp.timestamp().div_euclid(86_400).rem_euclid(1 << 16);
    let mut hasher = SipHasher24::new();
    hasher.write(format!("{team}\0{day}\0{event}\0{id}\0{uuid}").as_bytes());
    hasher.finish128().as_bytes()
}

/// The day before or after, for a time that is within an hour of it.
pub fn other_day(timestamp: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let hour = TimeDelta::hours(1);
    [timestamp - hour, timestamp + hour]
        .into_iter()
        .find(|other| other.date_naive() != timestamp.date_naive())
}

/// Two generations. When the newer is full, the older is forgotten, so it holds
/// between one and two times `generation` events.
pub struct Window {
    newer: HashSet<Key>,
    older: HashSet<Key>,
    generation: usize,
}

impl Window {
    /// Uses up to about `bytes`.
    pub fn new(bytes: u64) -> Self {
        // A set grows by doubling and is at most 7/8 full: up to 37 bytes per key.
        let generation = usize::try_from(bytes / 2 / 37).unwrap_or(usize::MAX);
        Self {
            newer: HashSet::new(),
            older: HashSet::new(),
            generation: generation.max(1000),
        }
    }

    /// False if it is there already.
    pub fn insert(&mut self, key: Key) -> bool {
        if self.older.contains(&key) || !self.newer.insert(key) {
            return false;
        }
        if self.newer.len() >= self.generation {
            self.older = std::mem::take(&mut self.newer);
        }
        true
    }

    pub fn contains(&self, key: &Key) -> bool {
        self.newer.contains(key) || self.older.contains(key)
    }

    /// For an event that is not stored now, but comes again.
    pub fn remove(&mut self, key: &Key) {
        self.newer.remove(key);
        self.older.remove(key);
    }

    /// Fills it with the last events that are stored, up to 3 days back.
    pub async fn load(&mut self, clickhouse: &ClickHouse) -> Result<(), clickhouse::Error> {
        // The newest go in last. Copied rows have version 0.
        let rows = clickhouse
            .statement(
                "SELECT sipHash128Reference(concat(toString(team_id), '\\0', \
                 toString(toUInt16(toDate(timestamp))), '\\0', event, '\\0', \
                 if(startsWith(distinct_id, 'cookieless_'), {cookieless:String}, distinct_id), \
                 '\\0', toString(uuid))) \
                 FROM (SELECT * FROM (SELECT team_id, timestamp, event, distinct_id, uuid, created_at \
                 FROM events WHERE created_at > now() - INTERVAL 3 DAY AND version > 0 \
                 ORDER BY created_at DESC LIMIT {limit:UInt64}) ORDER BY created_at) \
                 FORMAT RowBinary",
            )
            .param("cookieless", COOKIELESS)
            .param("limit", self.generation)
            .execute()
            .await?;
        for key in rows.as_chunks().0 {
            self.insert(*key);
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.newer.len() + self.older.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forgets_only_what_is_old() {
        let mut window = Window::new(0);
        let key = |n: u32| {
            let mut key = [0; 16];
            key[..4].copy_from_slice(&n.to_le_bytes());
            key
        };
        for n in 0..1500 {
            assert!(window.insert(key(n)));
        }
        assert!((0..1500).all(|n| !window.insert(key(n))));
        for n in 1500..2000 {
            window.insert(key(n));
        }
        assert!(window.insert(key(0)), "forgotten");
        assert!(!window.insert(key(1001)));
        assert!(window.len() <= 2000);
    }

    #[test]
    fn days_that_are_near() {
        let day = |text: &str| {
            let near = other_day(text.parse().unwrap())?;
            Some(near.date_naive().to_string())
        };
        assert_eq!(day("2025-06-15T23:59:59.5Z").unwrap(), "2025-06-16");
        assert_eq!(day("2025-06-16T00:00:00.6Z").unwrap(), "2025-06-15");
        assert_eq!(day("2025-06-16T12:00:00Z"), None);
    }

    #[test]
    fn the_key_has_every_part() {
        let time = DateTime::from_timestamp(1_750_000_000, 0).unwrap();
        let base = key(TeamId(1), time, "e", "d", Uuid::nil());
        assert_eq!(
            base,
            key(
                TeamId(1),
                time + chrono::Duration::hours(1),
                "e",
                "d",
                Uuid::nil()
            )
        );
        let day = time + chrono::Duration::days(1);
        for other in [
            key(TeamId(2), time, "e", "d", Uuid::nil()),
            key(TeamId(1), day, "e", "d", Uuid::nil()),
            key(TeamId(1), time, "f", "d", Uuid::nil()),
            key(TeamId(1), time, "e", "c", Uuid::nil()),
            key(TeamId(1), time, "e", "d", Uuid::max()),
        ] {
            assert_ne!(base, other);
        }
    }
}
