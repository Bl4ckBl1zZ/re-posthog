//! Destinations that do not run for each event: once in some time, for everybody or for each
//! person.

use std::collections::HashSet;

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
}

const SHORTEST: i64 = 60;
const LONGEST: i64 = 30 * 24 * 3600;

impl Masking {
    /// From a request. `null` is none.
    pub fn read(value: Value) -> Result<Option<Self>, ApiError> {
        if value.is_null() {
            return Ok(None);
        }
        let wrong = || {
            let detail = "Needs `by` (all, person or person_event) and `seconds`, from a minute \
                to 30 days, or null for the end of the day.";
            ApiError::invalid("masking", detail)
        };
        let masking: Self = serde_json::from_value(value).map_err(|_| wrong())?;
        let fits = |seconds: i64| (SHORTEST..=LONGEST).contains(&seconds);
        match masking.seconds.is_none_or(fits) {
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

/// Which of them may go on, in the same order. It belongs into the transaction that makes the
/// deliveries, so that none is lost if that fails.
pub async fn let_through(
    db: &mut sqlx::PgConnection,
    candidates: &[Candidate],
    now: DateTime<Utc>,
) -> Result<Vec<bool>, ApiError> {
    let mut seen = HashSet::new();
    // The first of its kind in this batch.
    let is_first: Vec<bool> = candidates
        .iter()
        .map(|one| one.masking.is_none() || seen.insert((one.destination, one.key.as_str())))
        .collect();
    let (mut destinations, mut keys, mut until) = (vec![], vec![], vec![]);
    for (one, first) in candidates.iter().zip(&is_first) {
        if let Some(masking) = one.masking.filter(|_| *first) {
            destinations.push(one.destination);
            keys.push(one.key.clone());
            until.push(masking.until(now));
        }
    }
    if destinations.is_empty() {
        return Ok(is_first);
    }
    let free: Vec<(Uuid, String)> = sqlx::query_as(
        "INSERT INTO destination_masks (destination_id, key, until)
         SELECT n.* FROM unnest($1::uuid[], $2::text[], $3::timestamptz[])
             AS n (destination, key, until)
         WHERE EXISTS (SELECT FROM destinations d WHERE d.id = n.destination)
         ON CONFLICT (destination_id, key) DO UPDATE SET until = excluded.until
             WHERE destination_masks.until <= $4
         RETURNING destination_id, key",
    )
    .bind(destinations)
    .bind(keys)
    .bind(until)
    .bind(now)
    .fetch_all(db)
    .await?;
    let free: HashSet<(Uuid, &str)> = free.iter().map(|(id, key)| (*id, key.as_str())).collect();
    let goes = candidates.iter().zip(is_first).map(|(one, first)| {
        first && (one.masking.is_none() || free.contains(&(one.destination, one.key.as_str())))
    });
    Ok(goes.collect())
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
            json!("all"),
        ] {
            assert!(Masking::read(wrong).is_err());
        }
    }

    #[test]
    fn a_person_is_known_by_their_id_or_the_distinct_id() {
        let mut event = crate::events::example(Some("paid"));
        let masking = |by| Masking {
            by,
            seconds: Some(60),
        };
        assert_eq!(masking(By::All).key(&event), "");
        assert_eq!(masking(By::Person).key(&event), event.person_id.to_string());
        event.person_id = Uuid::nil();
        assert_eq!(masking(By::PersonEvent).key(&event), "example-user paid");
    }
}
