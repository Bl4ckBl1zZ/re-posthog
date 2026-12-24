//! Destinations that do not run for each event: once in some time, for everybody or for each
//! person.

use std::collections::{BTreeSet, HashMap};

use app_core::error::ApiError;
use chrono::{DateTime, Days, NaiveTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::events::Event;

/// Whose event counts as the same again.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum By {
    All,
    Person,
    PersonEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Masking {
    pub by: By,
    /// From the first event on. `null`: until the end of the day in UTC.
    pub seconds: Option<i64>,
    /// The next one is sent after so many events, also if the time is not over: of 250 events
    /// in the time with 100 here, the 1st, the 101st and the 201st. `null`: only the time counts.
    #[serde(default)]
    pub events: Option<i64>,
}

const SHORTEST: i64 = 60;
const LONGEST: i64 = 30 * 24 * 3600;
const MOST_EVENTS: i64 = 1_000_000;

impl Masking {
    /// From a request. `null` is none.
    pub fn read(value: Value) -> Result<Option<Self>, ApiError> {
        if value.is_null() {
            return Ok(None);
        }
        let wrong = || {
            let detail = "Needs `by` (all, person or person_event) and `seconds`, from a minute \
                to 30 days, or null for the end of the day. `events` can be 2 to 1,000,000.";
            ApiError::invalid("masking", detail)
        };
        let masking: Self = serde_json::from_value(value).map_err(|_| wrong())?;
        let fits = |seconds: i64| (SHORTEST..=LONGEST).contains(&seconds);
        let is_count = |events: i64| (2..=MOST_EVENTS).contains(&events);
        match masking.seconds.is_none_or(fits) && masking.events.is_none_or(is_count) {
            true => Ok(Some(masking)),
            false => Err(wrong()),
        }
    }

    pub fn key(self, event: &Event) -> String {
        let person = match event.person_id.is_nil() {
            true => event.distinct_id.clone(),
            false => event.person_id.to_string(),
        };
        let key = match self.by {
            By::All => String::new(),
            By::Person => person,
            By::PersonEvent => format!("{person} {}", event.event),
        };
        // Postgres text has no NUL, and an index takes no long texts.
        let key = key.replace('\0', "\u{fffd}");
        match key.len() > 1000 {
            true => Uuid::new_v5(&Uuid::NAMESPACE_OID, key.as_bytes()).to_string(),
            false => key,
        }
    }

    pub fn until(self, now: DateTime<Utc>) -> DateTime<Utc> {
        match self.seconds {
            Some(seconds) => now + TimeDelta::seconds(seconds),
            None => (now.date_naive() + Days::new(1))
                .and_time(NaiveTime::MIN)
                .and_utc(),
        }
    }
}

/// An event for a destination, before it becomes a delivery.
pub struct Candidate {
    pub destination: Uuid,
    pub masking: Option<Masking>,
    /// Of [`Masking::key`]. Not used without one.
    pub key: String,
}

/// What is known of a key: until when it is quiet, and how many events there were since the
/// one that was sent, with it.
#[derive(Clone, Copy)]
struct State {
    until: DateTime<Utc>,
    seen: i64,
    is_changed: bool,
}

impl State {
    /// Whether one more event goes on.
    fn let_through(&mut self, masking: Masking, now: DateTime<Utc>) -> bool {
        let is_full = masking.events.is_some_and(|events| self.seen >= events);
        if self.until <= now || is_full {
            *self = Self {
                until: masking.until(now),
                seen: 1,
                is_changed: true,
            };
            return true;
        }
        if masking.events.is_some() {
            self.seen += 1;
            self.is_changed = true;
        }
        false
    }
}

/// Which of them may go on, in the same order. It belongs into the transaction that makes the
/// deliveries, so that none is lost if that fails.
pub async fn let_through(
    db: &mut sqlx::PgConnection,
    candidates: &[Candidate],
    now: DateTime<Utc>,
) -> Result<Vec<bool>, ApiError> {
    // Sorted, so that two that work at the same time do not wait for each other.
    let masked = candidates.iter().filter(|one| one.masking.is_some());
    let masked: BTreeSet<_> = masked
        .map(|one| (one.destination, one.key.as_str()))
        .collect();
    if masked.is_empty() {
        return Ok(vec![true; candidates.len()]);
    }
    let (ids, keys): (Vec<Uuid>, Vec<&str>) = masked.into_iter().unzip();
    // Those of a new key are over at once. Whoever is second waits here for the first one.
    sqlx::query(
        "INSERT INTO destination_masks (destination_id, key, until, seen)
         SELECT n.destination, n.key, $3, 0 FROM unnest($1::uuid[], $2::text[])
             AS n (destination, key)
         WHERE EXISTS (SELECT FROM destinations d WHERE d.id = n.destination)
         ON CONFLICT (destination_id, key) DO NOTHING",
    )
    .bind(&ids)
    .bind(&keys)
    .bind(now)
    .execute(&mut *db)
    .await?;
    let rows: Vec<(Uuid, String, DateTime<Utc>, i64)> = sqlx::query_as(
        "SELECT m.destination_id, m.key, m.until, m.seen FROM destination_masks m
         JOIN unnest($1::uuid[], $2::text[]) AS n (destination, key)
             ON m.destination_id = n.destination AND m.key = n.key
         ORDER BY m.destination_id, m.key FOR UPDATE OF m",
    )
    .bind(&ids)
    .bind(&keys)
    .fetch_all(&mut *db)
    .await?;
    let mut states: HashMap<(Uuid, &str), State> = HashMap::new();
    for (id, key, until, seen) in &rows {
        let state = State {
            until: *until,
            seen: *seen,
            is_changed: false,
        };
        states.insert((*id, key.as_str()), state);
    }
    let goes = candidates.iter().map(|one| match one.masking {
        None => true,
        // Without a state the destination was deleted a moment ago.
        Some(masking) => states
            .get_mut(&(one.destination, one.key.as_str()))
            .is_some_and(|state| state.let_through(masking, now)),
    });
    let goes: Vec<bool> = goes.collect();
    let (mut ids, mut keys, mut until, mut seen) = (vec![], vec![], vec![], vec![]);
    for ((id, key), state) in &states {
        if state.is_changed {
            ids.push(*id);
            keys.push(*key);
            until.push(state.until);
            seen.push(state.seen);
        }
    }
    sqlx::query(
        "UPDATE destination_masks m SET until = n.until, seen = n.seen
         FROM unnest($1::uuid[], $2::text[], $3::timestamptz[], $4::bigint[])
             AS n (destination, key, until, seen)
         WHERE m.destination_id = n.destination AND m.key = n.key",
    )
    .bind(ids)
    .bind(keys)
    .bind(until)
    .bind(seen)
    .execute(db)
    .await?;
    Ok(goes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_day_ends_at_midnight_and_wrong_ones_are_refused() {
        let now = "2026-12-24T22:10:00Z".parse().unwrap();
        let day = json!({"by": "person", "seconds": null});
        let day = Masking::read(day).unwrap().unwrap();
        let end: DateTime<Utc> = "2026-12-25T00:00:00Z".parse().unwrap();
        assert_eq!(day.until(now), end);
        assert_eq!(Masking::read(Value::Null).unwrap(), None);
        for wrong in [
            json!({"by": "group", "seconds": 60}),
            json!({"by": "all", "seconds": 1}),
            json!({"by": "all", "seconds": 60, "events": 1}),
            json!({"by": "all", "seconds": 60, "events": 1_000_001}),
            json!("all"),
        ] {
            assert!(Masking::read(wrong).is_err());
        }
    }

    #[test]
    fn after_so_many_events_the_next_one_goes() {
        let now: DateTime<Utc> = "2026-12-24T22:10:00Z".parse().unwrap();
        let mut masking = Masking {
            by: By::All,
            seconds: Some(3600),
            events: Some(3),
        };
        let new = State {
            until: now,
            seen: 0,
            is_changed: false,
        };
        let mut state = new;
        let goes: Vec<bool> = (0..7).map(|_| state.let_through(masking, now)).collect();
        assert_eq!(goes, [true, false, false, true, false, false, true]);
        // The time counts from the last one that was sent.
        assert!(!state.let_through(masking, now + TimeDelta::minutes(59)));
        assert!(state.let_through(masking, now + TimeDelta::minutes(60)));
        masking.events = None;
        let mut state = new;
        let goes: Vec<bool> = (0..4).map(|_| state.let_through(masking, now)).collect();
        assert_eq!(goes, [true, false, false, false]);
    }

    #[test]
    fn a_person_is_known_by_their_id_or_the_distinct_id() {
        let mut event = crate::events::example(Some("paid"));
        let masking = |by| Masking {
            by,
            seconds: Some(60),
            events: None,
        };
        assert_eq!(masking(By::All).key(&event), "");
        assert_eq!(masking(By::Person).key(&event), event.person_id.to_string());
        event.person_id = Uuid::nil();
        assert_eq!(masking(By::PersonEvent).key(&event), "example-user paid");
    }
}
