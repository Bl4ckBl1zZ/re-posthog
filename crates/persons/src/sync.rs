//! What a repeated copy from the old instance needs beyond `PersonStore::import`, which
//! only adds: values that changed there, persons that were deleted there, and distinct ids
//! that went to another person there.

use std::collections::HashMap;

use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::JobQueue;
use app_core::persons::{MAX_PROPERTIES_BYTES, Properties};
use chrono::{DateTime, Utc};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use crate::PgPersons;
use crate::edit::{Also, remove};
use crate::erase::{self, Request};
use crate::store::{Group, load_groups, save_groups};
use crate::text::{clean, clean_all, is_long, size_all};
use crate::work::{Outbox, is_first_value, override_row};

/// Which properties somebody had, with hashes of the names and values: 8 bytes each. Says
/// nothing about the values to a reader.
pub fn fingerprint(properties: &Properties) -> Vec<u8> {
    let mut pairs: Vec<[u8; 8]> = clean_all(properties.clone())
        .iter()
        .map(|(key, value)| pair(key, value))
        .collect();
    pairs.sort_unstable();
    pairs.concat()
}

/// Which value a [`fingerprint`] has for this property: None if none, else whether it is
/// this one.
pub fn had(fingerprint: &[u8], key: &str, value: &Value) -> Option<bool> {
    let [a, b, c, d, rest @ ..] = pair(key, value);
    let mut pairs = fingerprint.as_chunks::<8>().0.iter();
    pairs
        .find(|pair| pair[..4] == [a, b, c, d])
        .map(|pair| pair[4..] == rest)
}

fn short(text: &str) -> [u8; 4] {
    let hash = Sha256::digest(text.as_bytes());
    [hash[0], hash[1], hash[2], hash[3]]
}

fn pair(key: &str, value: &Value) -> [u8; 8] {
    let ([a, b, c, d], [e, f, g, h]) = (short(key), short(&value.to_string()));
    [a, b, c, d, e, f, g, h]
}

/// A person or group of the old instance: its [`fingerprint`] at the last copy, and what it
/// has there now.
#[derive(Debug, Clone)]
pub struct Revision<K> {
    pub key: K,
    pub was: Vec<u8>,
    pub now: Properties,
    /// Of a property that changed on both sides the value from there counts.
    pub wins: bool,
}

/// A group with its type.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupKey {
    pub type_index: u8,
    pub key: String,
    /// For a group that does not exist here.
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Default)]
pub struct Revised<K> {
    /// Not here, so nothing was changed.
    pub missing: Vec<K>,
    /// Have a property that changed on both sides, to different values.
    pub conflicts: Vec<K>,
}

/// Changes `ours` as the old instance has changed since then. A property that has changed
/// here too stays as it is, unless the old instance `wins`. Returns whether something changed,
/// and whether something has changed on both sides.
fn revise(ours: &mut Properties, was: &[u8], now: &Properties, wins: bool) -> (bool, bool) {
    let mut before: HashMap<[u8; 4], [u8; 4]> = HashMap::new();
    for pair in was.as_chunks::<8>().0 {
        let [a, b, c, d, e, f, g, h] = *pair;
        before.insert([a, b, c, d], [e, f, g, h]);
    }
    let (mut changed, mut conflict) = (false, false);
    let mut result = ours.clone();
    for (key, value) in now {
        let hash = short(&value.to_string());
        let old = before.remove(&short(key));
        let mine = ours.get(key);
        if old == Some(hash) || mine == Some(value) {
            continue;
        }
        let is_untouched = match (old, mine) {
            // New there.
            (None, None) => true,
            (Some(old), Some(mine)) => short(&mine.to_string()) == old,
            // Made on both sides, or removed here.
            _ => false,
        };
        // The first values come from the old instance, which has seen the person first.
        if is_untouched || (mine.is_some() && is_first_value(key)) {
            result.insert(key.clone(), value.clone());
            changed = true;
        } else {
            conflict = true;
            // Nobody has to miss a value that was removed here on purpose.
            if wins && mine.is_some() {
                result.insert(key.clone(), value.clone());
                changed = true;
            }
        }
    }
    // What is left was removed there.
    if !before.is_empty() {
        for (key, value) in ours.iter() {
            if before.get(&short(key)) == Some(&short(&value.to_string())) {
                result.remove(key);
                changed = true;
            }
        }
    }
    if changed && size_all(&result) <= MAX_PROPERTIES_BYTES {
        *ours = result;
        return (true, conflict);
    }
    (false, conflict || changed)
}

impl PgPersons {
    /// Brings changes of properties. The uuid of a person that was merged away here means
    /// the one it was merged into.
    pub async fn revise(
        &self,
        team: TeamId,
        persons: Vec<Revision<Uuid>>,
    ) -> Result<Revised<Uuid>, ApiError> {
        let mut out = Revised {
            missing: vec![],
            conflicts: vec![],
        };
        if persons.is_empty() {
            return Ok(out);
        }
        let mut work = self.begin(team).await?;
        let uuids: Vec<Uuid> = persons.iter().map(|person| person.key).collect();
        let none = std::collections::HashSet::new();
        let merged = work.history(&uuids, &none).await?.merged;
        let targets = merged.values().copied().collect();
        work.load(none, uuids, targets).await?;
        for person in persons {
            let merged = merged.get(&person.key).and_then(|id| work.by_id(*id));
            let Some(index) = work.by_uuid(person.key).or(merged) else {
                out.missing.push(person.key);
                continue;
            };
            let now = clean_all(person.now);
            if work.revise(index, |ours| revise(ours, &person.was, &now, person.wins)) {
                out.conflicts.push(person.key);
            }
        }
        work.save().await?;
        work.commit().await?;
        Ok(out)
    }

    /// The same for groups. Those that do not exist are made.
    pub async fn revise_groups(
        &self,
        team: TeamId,
        groups: Vec<Revision<GroupKey>>,
    ) -> Result<Revised<GroupKey>, ApiError> {
        let mut out = Revised {
            missing: vec![],
            conflicts: vec![],
        };
        if groups.is_empty() {
            return Ok(out);
        }
        let mut work = self.begin(team).await?;
        let places = groups.iter();
        let places = places.map(|group| (group.key.type_index, clean(&group.key.key)));
        let places: Vec<_> = places.collect();
        let mut stored = load_groups(&mut work, places.iter()).await?;
        for group in groups {
            let now = clean_all(group.now);
            let place = (group.key.type_index, clean(&group.key.key));
            let Some(ours) = stored.get_mut(&place) else {
                if is_long(&place.1) || size_all(&now) > MAX_PROPERTIES_BYTES {
                    out.missing.push(group.key);
                } else {
                    stored.insert(place, Group::new(group.key.created_at, now));
                }
                continue;
            };
            let (changed, conflict) = revise(&mut ours.properties, &group.was, &now, group.wins);
            ours.changed |= changed;
            if conflict {
                out.conflicts.push(group.key);
            }
        }
        save_groups(&mut work, stored).await?;
        work.commit().await?;
        Ok(out)
    }

    /// Deletes persons that were deleted at the old instance at `at` or before. Who comes
    /// back there later can be copied again. Returns how many there were.
    pub async fn delete_copied(
        &self,
        team: TeamId,
        uuids: &[Uuid],
        at: DateTime<Utc>,
        delete_events: bool,
        jobs: &dyn JobQueue,
    ) -> Result<usize, ApiError> {
        let mut work = self.begin(team).await?;
        work.now = at;
        let persons: Vec<(i64, Uuid)> = sqlx::query_as(
            "SELECT id, uuid FROM persons WHERE team_id = $1 AND uuid = ANY($2)
             ORDER BY id FOR UPDATE",
        )
        .bind(team)
        .bind(uuids)
        .fetch_all(&mut *work.transaction)
        .await?;
        let count = persons.len();
        if count == 0 {
            return Ok(0);
        }
        let also = Also {
            events: delete_events,
            recordings: false,
        };
        remove(&mut work, persons, also).await?;
        if delete_events {
            let request = Request {
                team,
                requested_at: at,
            };
            let job = erase::job(&request).map_err(ApiError::internal)?;
            jobs.enqueue_in(&mut work.transaction, job).await?;
        }
        work.commit().await?;
        Ok(count)
    }

    /// Gives distinct ids to other persons, without a merge: someone split a person at the
    /// old instance. Ids and persons that do not exist are left out.
    pub async fn give(&self, team: TeamId, ids: Vec<(String, Uuid)>) -> Result<(), ApiError> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut work = self.begin(team).await?;
        let (ids, persons): (Vec<String>, Vec<Uuid>) =
            ids.into_iter().map(|(id, uuid)| (clean(&id), uuid)).unzip();
        let moved: Vec<(String, Uuid)> = sqlx::query_as(
            "UPDATE person_distinct_ids AS id SET person_id = person.id, version = $4
             FROM unnest($2::text[], $3::uuid[]) AS new (distinct_id, uuid)
             JOIN persons AS person ON person.team_id = $1 AND person.uuid = new.uuid
             WHERE id.team_id = $1 AND id.distinct_id = new.distinct_id
                 AND id.person_id <> person.id
             RETURNING id.distinct_id, person.uuid",
        )
        .bind(team)
        .bind(ids)
        .bind(persons)
        .bind(work.version)
        .fetch_all(&mut *work.transaction)
        .await?;
        let mut outbox = Outbox::default();
        for (id, person) in moved {
            outbox.add(
                "override",
                override_row(team, &id, person, work.version, false),
            );
        }
        work.enqueue(outbox).await?;
        work.commit().await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn map(value: Value) -> Properties {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn the_first_values_are_those_of_the_old_instance() {
        let first =
            json!({"$creator_event_uuid": "there", "$initial_os": "there", "plan": "there"});
        let mut ours =
            map(json!({"$creator_event_uuid": "here", "$initial_os": "here", "plan": "here"}));
        assert_eq!(revise(&mut ours, &[], &map(first), false), (true, true));
        let wanted =
            json!({"$creator_event_uuid": "there", "$initial_os": "there", "plan": "here"});
        assert_eq!(ours, map(wanted));
    }

    #[test]
    fn only_what_changed_there_and_not_here_is_taken() {
        let was = fingerprint(&map(json!({
            "same": 1, "theirs": 1, "ours": 1, "both": 1, "gone": 1, "gone_ours": 1, "deleted": 1,
        })));
        let now = map(json!({
            "same": 1, "theirs": 2, "ours": 1, "both": 2, "deleted": 2, "new": 1, "new_both": 1,
        }));
        let mut ours = map(json!({
            "same": 1, "theirs": 1, "ours": 3, "both": 3, "gone": 1, "gone_ours": 3, "new_both": 3,
            "own": 1,
        }));
        let mut theirs = ours.clone();
        assert_eq!(revise(&mut theirs, &was, &now, true), (true, true));
        // Also what was removed or changed only here stays.
        assert_eq!(
            theirs,
            map(json!({
                "same": 1, "theirs": 2, "ours": 3, "both": 2, "gone_ours": 3, "new": 1,
                "new_both": 1, "own": 1,
            }))
        );
        assert_eq!(revise(&mut ours, &was, &now, false), (true, true));
        assert_eq!(
            ours,
            map(json!({
                "same": 1, "theirs": 2, "ours": 3, "both": 3, "gone_ours": 3, "new": 1,
                "new_both": 3, "own": 1,
            }))
        );
        // The same again changes nothing.
        let was = fingerprint(&now);
        assert_eq!(revise(&mut ours, &was, &now, false), (false, false));
    }
}
