//! Persons and groups, as ingestion and flags see them.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::error::ApiError;
use crate::event::read_properties;
use crate::ids::{ProjectId, TeamId};

pub type Properties = Map<String, Value>;

/// Uuid of a new person, by PostHog's formula, so that both systems give the same
/// one. The distinct id is the first one seen, and also the one of an event
/// without a person. Copied persons can have another uuid.
pub fn person_uuid(team: TeamId, distinct_id: &str) -> Uuid {
    const NAMESPACE: Uuid = Uuid::from_u128(0x932979b4_65c3_4424_8467_0b66ec27bc22);
    Uuid::new_v5(&NAMESPACE, format!("{team}:{distinct_id}").as_bytes())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeKind {
    /// `$identify` and `$create_alias`: refused if the source is identified. Also if
    /// the event's own id is new: it gets a person of its own.
    Safe,
    /// `$merge_dangerously`.
    Force,
}

/// Merges the person of `source` into the person of the event's distinct id. If only
/// one of the two ids has a person, the other one joins it.
#[derive(Debug, Clone, PartialEq)]
pub struct Merge {
    pub source: String,
    pub kind: MergeKind,
}

/// As in PostHog. Longer ids, group keys and group types are not stored. They would
/// not fit in an index.
pub const MAX_ID_CHARS: usize = 400;

/// Limit for the properties of a person or a group, as JSON text. As in PostHog.
pub const MAX_PROPERTIES_BYTES: usize = 655_360;

/// What one event does to its person. The caller has worked out the changes from
/// the event, including the `$initial_*` properties.
#[derive(Debug, Clone, PartialEq)]
pub struct PersonChange {
    /// At most 200 characters, cut by capture.
    pub distinct_id: String,
    /// A person that this event creates gets it as `$creator_event_uuid`.
    pub event_uuid: Uuid,
    pub timestamp: DateTime<Utc>,
    /// False for `$process_person_profile: false`: nothing is created or changed.
    pub process: bool,
    pub merge: Option<Merge>,
    /// The event marks the person as identified, also if there is nothing to merge.
    pub identify: bool,
    /// Save every change of properties. Otherwise new values of properties that change
    /// all the time, such as `$browser`, wait for a change that is worth a write. As in
    /// PostHog, true for the events `$set`, `$identify`, `$create_alias` and
    /// `$merge_dangerously`.
    pub force: bool,
    /// Applied as in PostHog: first `set_once` for keys that are missing, then
    /// `set`, then `unset` for keys that the person had before this event.
    pub set: Properties,
    pub set_once: Properties,
    pub unset: Vec<String>,
    /// If it is there, `set`, `set_once` and `unset` are empty, and [`PersonChange::read`] gives
    /// them, unless it is too large.
    pub unread: Option<Unread>,
}

/// What an event sets, as JSON objects, and the list of what it removes. Small values take up to a hundred times the memory of
/// their text, and a batch can be full of them. So a large change stays a text until its person
/// is worked on, one after the other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unread {
    Text {
        set: String,
        set_once: String,
        unset: String,
    },
    /// Reading it alone could fill the memory, and it is too large for a person. That stays as it
    /// is, apart from merges, and the result says so.
    TooLarge,
}

impl PersonChange {
    /// The same change with everything read, unless it is [`Unread::TooLarge`].
    #[must_use]
    pub fn read(&self) -> Self {
        let Some(Unread::Text {
            set,
            set_once,
            unset,
        }) = &self.unread
        else {
            return self.clone();
        };
        let set = read_object(set);
        let mut set_once = read_object(set_once);
        set_once.retain(|key, _| !set.contains_key(key));
        Self {
            distinct_id: self.distinct_id.clone(),
            merge: self.merge.clone(),
            unset: serde_json::from_str(unset).unwrap_or_default(),
            set,
            set_once,
            unread: None,
            ..*self
        }
    }
}

/// Never fails: see [`read_properties`].
fn read_object(json: &str) -> Properties {
    serde_json::from_str(json).unwrap_or_else(|_| {
        // Only the values that need it are repaired.
        let values: BTreeMap<String, Box<RawValue>> =
            serde_json::from_str(json).unwrap_or_default();
        let read = |(key, value): (String, Box<RawValue>)| {
            let value = read_value(value.get());
            (key, value)
        };
        values.into_iter().map(read).collect()
    })
}

/// Reads one JSON value. Never fails: see [`read_properties`].
#[must_use]
pub fn read_value(json: &str) -> Value {
    serde_json::from_str(json).unwrap_or_else(|_| {
        let object = RawValue::from_string(format!("{{\"value\":{json}}}"));
        let object = object.map(|object| read_properties(&object));
        object
            .unwrap_or_default()
            .remove("value")
            .unwrap_or_default()
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PersonMode {
    Full,
    Propertyless,
    /// Processing was off, but the id belongs to a known person.
    ForceUpgrade,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MergeRefusal {
    /// One of the ids stands for many people, such as `anonymous`, or the source is
    /// longer than [`MAX_ID_CHARS`].
    IllegalId,
    SourceIdentified,
}

/// The person after one event, to be stored with that event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersonResult {
    pub person_id: Uuid,
    pub created_at: DateTime<Utc>,
    /// Empty unless the mode is `Full`. Events that change nothing share one copy.
    pub properties: Arc<Properties>,
    pub mode: PersonMode,
    pub refused: Option<MergeRefusal>,
    /// The new properties were over [`MAX_PROPERTIES_BYTES`], so the old ones stay.
    pub too_large: bool,
}

/// How many properties the results of one batch may still have, for all of its projects.
/// Anyone with a public token can make persons with 640 KB each.
#[derive(Debug, Clone)]
pub struct Room {
    /// As JSON text.
    pub bytes: usize,
    /// In memory, where many short values need much more than their text.
    pub weight: usize,
    /// Persons that are shown without their properties.
    pub hidden: usize,
    /// The process ended again and again with this batch, so it goes on in smaller parts.
    pub is_careful: bool,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            bytes: 64 << 20,
            weight: 128 << 20,
            hidden: 0,
            is_careful: false,
        }
    }
}

impl Room {
    /// Persons that need less memory are shown even without room: a batch has only so many
    /// events.
    const SMALL: usize = 8 << 10;

    /// An eighth of the usual one.
    #[must_use]
    pub fn careful() -> Self {
        let usual = Self::default();
        Self {
            bytes: usual.bytes / 8,
            weight: usual.weight / 8,
            is_careful: true,
            ..usual
        }
    }

    #[must_use]
    pub fn is_full(&self) -> bool {
        self.bytes == 0 || self.weight == 0
    }

    /// Takes the room for these properties, which need `size` bytes as text. Gives empty
    /// ones back if there is none.
    pub fn show(&mut self, properties: &Arc<Properties>, size: usize) -> Arc<Properties> {
        let weight = weight_of(properties);
        if self.is_full() && weight > Self::SMALL {
            self.hidden += 1;
            return Arc::default();
        }
        self.bytes = self.bytes.saturating_sub(size);
        self.weight = self.weight.saturating_sub(weight);
        properties.clone()
    }
}

/// About how many bytes of memory a value takes.
#[must_use]
pub fn weight(value: &Value) -> usize {
    size_of::<Value>()
        + match value {
            Value::String(text) => text.len(),
            // Neither takes less, also with a single item.
            Value::Array(items) if !items.is_empty() => {
                items.iter().map(weight).sum::<usize>().max(128)
            }
            Value::Object(properties) if !properties.is_empty() => 640 + weight_of(properties),
            _ => 0,
        }
}

/// About how many bytes of memory the properties take.
fn weight_of(properties: &Properties) -> usize {
    // The key with its own allocation, and a tree that is not full.
    let own = |key: &String| 48 + key.len();
    let weights = properties
        .iter()
        .map(|(key, value)| own(key) + weight(value));
    weights.sum()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    /// Key in Postgres.
    pub id: i64,
    pub uuid: Uuid,
    pub created_at: DateTime<Utc>,
    pub is_identified: bool,
    pub properties: Properties,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GroupChange {
    /// If it is there, `set` is empty, and [`GroupChange::read`] gives it.
    pub unread: Option<String>,
    pub type_index: u8,
    pub key: String,
    pub set: Properties,
    pub timestamp: DateTime<Utc>,
}

impl GroupChange {
    /// What it sets, with everything read.
    #[must_use]
    pub fn read(self) -> Properties {
        self.unread.map_or(self.set, |unread| read_object(&unread))
    }
}

/// A person copied from PostHog.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedPerson {
    pub uuid: Uuid,
    pub created_at: DateTime<Utc>,
    pub is_identified: bool,
    pub version: i64,
    pub properties: Properties,
    /// With their versions.
    pub distinct_ids: Vec<(String, i64)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub created: u64,
    /// Existed already. Also counts those that did not change.
    pub updated: u64,
    /// Existing persons that were merged into an imported one.
    pub merged: u64,
    /// Deleted or split off here, so not imported.
    pub skipped: u64,
}

/// Passes [`check_person_store_contract`](crate::testing::check_person_store_contract).
///
/// Content never makes a call fail: NUL becomes U+FFFD in keys, values, distinct
/// ids, group keys and group types, as in PostHog; what is too long or too large is
/// left out as described below; times are limited to what Postgres can store. So an
/// error is always temporary. It means that nothing was changed, and the caller
/// tries again.
#[async_trait]
pub trait PersonStore: Send + Sync {
    /// Applies the changes in order, in one transaction, and returns one result
    /// for each.
    ///
    /// There is exactly one call per team and prepared log batch, and `batch` is
    /// its token. If it was the last one applied for this team, nothing is changed
    /// and the stored results are returned: applying a merge twice can give another
    /// result. All teams in a log batch share its token, so it counts per team.
    ///
    /// On such a repeat the changes can differ, because a setting of the team changed
    /// in between. There is still one result for each: the stored one for the same
    /// event uuid, or else the person as it is now.
    ///
    /// Properties are per event, but one call holds at most about 64 MB of them. After
    /// that, the remaining events of a person can share its last properties, and those of
    /// other persons with many properties have none.
    ///
    /// A merge also moves `flag_hash_key_overrides` and `static_cohort_members` in
    /// the same transaction. Where both persons have a row, the target's stays, except
    /// that a real hash key replaces `$posthog_cookieless`.
    ///
    /// For that, others who write these tables follow two rules. Rows of several
    /// persons in one transaction are written in the order of the persons' ids in
    /// Postgres. `static_cohort_members` has no foreign key to persons, so members are
    /// added with `INSERT … SELECT … FROM persons … FOR KEY SHARE`: otherwise a merge
    /// at the same moment leaves the member with a person that is gone.
    async fn apply(
        &self,
        team: TeamId,
        batch: &str,
        changes: Vec<PersonChange>,
    ) -> Result<Vec<PersonResult>, ApiError>;

    /// The same, but the properties come out of the room that the whole batch has. After
    /// an error, `room` means nothing.
    async fn apply_within(
        &self,
        team: TeamId,
        batch: &str,
        changes: Vec<PersonChange>,
        _room: &mut Room,
    ) -> Result<Vec<PersonResult>, ApiError> {
        self.apply(team, batch, changes).await
    }

    /// Adds copied persons, also while events arrive. Can be repeated.
    ///
    /// If a person exists, it keeps its properties and gets those it lacks;
    /// `$initial_*` properties come from the import, and the earlier `created_at`
    /// stays. An imported uuid that was merged away here means the person it was
    /// merged into, which keeps its uuid. Any other person that owns one of the
    /// distinct ids is merged into the imported one, and its newer values win.
    /// Persons that were deleted here after they were created there are skipped, by
    /// their uuid or one of their distinct ids. A distinct id that was split off here
    /// stays where it is, unless the copied person has no other one.
    async fn import(
        &self,
        team: TeamId,
        persons: Vec<ImportedPerson>,
    ) -> Result<ImportReport, ApiError>;

    /// Setting the same properties again is harmless, so there is no batch. Changes
    /// with a key over [`MAX_ID_CHARS`], or that make the properties too large, are
    /// left out.
    async fn apply_groups(&self, team: TeamId, changes: Vec<GroupChange>) -> Result<(), ApiError>;

    /// Index of a group type, made if there is room. `None`: all five are taken, or
    /// the name is over [`MAX_ID_CHARS`].
    async fn group_index(
        &self,
        project: ProjectId,
        group_type: &str,
    ) -> Result<Option<u8>, ApiError>;

    /// Known group types with their index.
    async fn group_types(&self, project: ProjectId) -> Result<Vec<(String, u8)>, ApiError>;

    async fn person(&self, team: TeamId, distinct_id: &str) -> Result<Option<Person>, ApiError>;

    async fn group_properties(
        &self,
        team: TeamId,
        type_index: u8,
        key: &str,
    ) -> Result<Option<Properties>, ApiError>;
}
