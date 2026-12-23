//! One transaction on the persons of a team. Loads the rows that a call needs,
//! changes them in memory, and writes each changed row once.
//!
//! Everything that changes persons or distinct ids holds the team's lock first, so
//! two of these never interleave or deadlock, and what was loaded stays true until the
//! commit. The writers of flag overrides do not have that lock. They only meet a merge
//! or a deletion at the rows of the persons, which both lock in the order of their
//! ids. If someone does not, Postgres ends one of the two, and the caller tries again.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};

use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::persons::{
    ImportReport, ImportedPerson, MAX_PROPERTIES_BYTES, MergeKind, MergeRefusal, PersonChange,
    PersonMode, PersonResult, Properties, Room, person_uuid,
};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::text::{
    clean, clean_all, clean_time, is_illegal, is_long, is_volatile, size_all, size_of, trim,
};

/// Properties of stored persons that are in memory at a time, as JSON text. More are
/// changed one part after the other.
pub(crate) const PART_BYTES: usize = 8 * 1024 * 1024;

const CREATOR: &str = "$creator_event_uuid";

/// Values that the first events of a person have set. Where both have one, that of the old
/// instance counts, which has seen the person first.
pub(crate) fn is_first_value(key: &str) -> bool {
    key.starts_with("$initial_") || key == CREATOR
}

/// How long events and imports wait for their turn. Their callers try again.
pub(crate) const PATIENT: Duration = Duration::from_secs(60);
/// How long a person waits for an answer. A batch of events can take several seconds if
/// the disk is slow, and so can the deletion of many persons.
pub(crate) const BRIEF: Duration = Duration::from_secs(20);

/// The hash of `id` in the table `detached_distinct_ids`. `$1` is the team.
const ID_HASH: &str =
    "substring(sha256(convert_to(concat($1::bigint, ':', id), 'UTF8')) FROM 1 FOR 16)";

type Turn = tokio::sync::Mutex<()>;

/// Who waits here has no connection yet. Otherwise a team that is busy for long would
/// take all of them, and nobody else could do anything.
fn turn(team: TeamId) -> Arc<Turn> {
    static TURNS: LazyLock<Mutex<HashMap<TeamId, Weak<Turn>>>> = LazyLock::new(Mutex::default);
    let mut turns = TURNS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(turn) = turns.get(&team).and_then(Weak::upgrade) {
        return turn;
    }
    turns.retain(|_, turn| turn.strong_count() > 0);
    let turn = Arc::new(Turn::default());
    turns.insert(team, Arc::downgrade(&turn));
    turn
}

/// Those of the ids that were deleted or split off here at some time.
pub(crate) async fn detached_ids(
    pool: &PgPool,
    team: TeamId,
    distinct_ids: &[String],
) -> Result<HashSet<String>, sqlx::Error> {
    let select = AssertSqlSafe(format!(
        "SELECT id FROM unnest($2::text[]) AS id
         JOIN detached_distinct_ids ON team_id = $1 AND id_hash = {ID_HASH}"
    ));
    let ids = sqlx::query_scalar(select).bind(team).bind(distinct_ids);
    Ok(ids.fetch_all(pool).await?.into_iter().collect())
}

/// Counts the round trips. Tests use it to cut the connection at each of them.
#[derive(Clone, Default)]
pub(crate) struct Steps {
    #[cfg(test)]
    pub(crate) taken: Arc<std::sync::atomic::AtomicUsize>,
    #[cfg(test)]
    pub(crate) cut_at: Option<usize>,
}

impl Steps {
    pub(crate) async fn next(&self, _connection: &mut PgConnection) {
        #[cfg(test)]
        {
            let step = 1 + self.taken.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.cut_at == Some(step) {
                let cut = sqlx::query("SELECT pg_terminate_backend(pg_backend_pid())");
                assert!(cut.execute(_connection).await.is_err());
            }
        }
    }
}

struct Person {
    /// Row in Postgres. `None` if this call makes the person.
    id: Option<i64>,
    uuid: Uuid,
    created_at: DateTime<Utc>,
    is_identified: bool,
    /// Of a copied person that is new here.
    version: i64,
    properties: Arc<Properties>,
    /// Of the properties as JSON text.
    size: usize,
    /// What the last result got.
    shown: Option<Arc<Properties>>,
    /// The row has to be written, with a new version.
    changed: bool,
    merged_into: Option<usize>,
    /// Persons that were merged into this one. The first ones win.
    absorbed: Vec<usize>,
}

struct DistinctId {
    /// The person at first. It can be merged into another one.
    person: usize,
    /// Version of the row, if there is one.
    stored: Option<i64>,
    imported: Option<i64>,
}

pub(crate) struct Work {
    pub(crate) transaction: Transaction<'static, Postgres>,
    pub(crate) steps: Steps,
    pub(crate) team: TeamId,
    /// Of all rows that this transaction writes, or this part of it. Higher than any
    /// before.
    pub(crate) version: i64,
    pub(crate) now: DateTime<Utc>,
    opted_out: bool,
    /// Events may have arrived already.
    is_live: bool,
    /// Persons were deleted, so ClickHouse can have deleted overrides with a higher
    /// version than a copied row has.
    has_deletions: bool,
    persons: Vec<Person>,
    by_uuid: HashMap<Uuid, usize>,
    by_id: HashMap<i64, usize>,
    ids: HashMap<String, DistinctId>,
    /// For the properties in the results.
    pub(crate) room: Room,
    /// Given back after the transaction.
    _turn: tokio::sync::OwnedMutexGuard<()>,
}

/// What an import has to know about earlier changes here.
pub(crate) struct History {
    /// Persons that were merged away, with the person that has their data.
    pub(crate) merged: HashMap<Uuid, i64>,
    pub(crate) deleted: HashMap<Uuid, DateTime<Utc>>,
    pub(crate) deleted_ids: HashMap<String, DateTime<Utc>>,
    pub(crate) split_ids: HashSet<String>,
}

/// The lock of everything that changes persons or groups of a team.
fn lock_key(team: TeamId) -> i64 {
    (0x7065_7273 << 32) ^ team.0
}

/// A distinct id, the row of its person, and its version.
type IdRow = (String, i64, i64);

type PersonRow = (i64, Uuid, DateTime<Utc>, bool, i64, String);

/// ClickHouse has no other times.
pub(crate) fn clickhouse_time(time: DateTime<Utc>) -> String {
    let (first, last) = (-2_208_988_800_000, 10_413_791_999_999);
    let time = DateTime::from_timestamp_millis(time.timestamp_millis().clamp(first, last));
    let time = time.unwrap_or_default();
    time.format("%Y-%m-%d %H:%M:%S%.3f").to_string()
}

pub(crate) fn override_row(
    team: TeamId,
    distinct_id: &str,
    person: Uuid,
    version: i64,
    is_deleted: bool,
) -> String {
    json!({
        "team_id": team, "distinct_id": distinct_id, "person_id": person,
        "version": version, "is_deleted": u8::from(is_deleted),
    })
    .to_string()
}

fn person_row(team: TeamId, person: &Person, properties: &str, version: i64) -> String {
    json!({
        "team_id": team, "id": person.uuid, "properties": properties,
        "is_identified": person.is_identified, "version": version, "is_deleted": 0,
        "created_at": clickhouse_time(person.created_at),
    })
    .to_string()
}

pub(crate) fn empty_person_row(
    team: TeamId,
    uuid: Uuid,
    created_at: DateTime<Utc>,
    version: i64,
) -> String {
    json!({
        "team_id": team, "id": uuid, "properties": "{}", "is_identified": false,
        "version": version, "is_deleted": 0, "created_at": clickhouse_time(created_at),
    })
    .to_string()
}

pub(crate) fn deleted_person_row(team: TeamId, uuid: Uuid, version: i64) -> String {
    json!({
        "team_id": team, "id": uuid, "properties": "{}", "is_identified": false,
        "version": version, "is_deleted": 1, "created_at": "1970-01-01 00:00:00.000",
    })
    .to_string()
}

impl Work {
    /// Waits for the team's turn, at most this long.
    pub(crate) async fn begin(
        pool: &PgPool,
        team: TeamId,
        steps: Steps,
        wait: Duration,
    ) -> Result<Self, ApiError> {
        let started = Instant::now();
        let turn = tokio::time::timeout(wait, turn(team).lock_owned()).await;
        let turn = turn.map_err(|_| {
            ApiError::Unavailable("Persons of this project are being changed. Try again.".into())
        })?;
        // Another process can have the lock. One round trip: these are all numbers.
        let left = wait.saturating_sub(started.elapsed()).as_millis().max(1);
        let begin = format!(
            "BEGIN; SET LOCAL lock_timeout = '{left}ms'; SELECT pg_advisory_xact_lock({});
             SET LOCAL lock_timeout = '{}ms'",
            lock_key(team),
            wait.as_millis(),
        );
        let mut transaction = pool.begin_with(AssertSqlSafe(begin)).await?;
        steps.next(&mut transaction).await;
        // A statement of its own: it sees what was committed while we waited.
        let (version, now, opted_out, is_live, has_deletions) = sqlx::query_as(
            "WITH version AS (
                 INSERT INTO person_versions AS known (team_id, last_version)
                 VALUES ($1, (extract(epoch FROM clock_timestamp()) * 1000000)::bigint)
                 ON CONFLICT (team_id) DO UPDATE
                 SET last_version = greatest(known.last_version + 1, excluded.last_version)
                 RETURNING last_version
             )
             SELECT last_version, clock_timestamp(),
                 coalesce((SELECT person_processing_opt_out FROM teams WHERE id = $1), false),
                 EXISTS (SELECT FROM person_batches WHERE team_id = $1),
                 EXISTS (SELECT FROM person_deletions WHERE team_id = $1)
             FROM version",
        )
        .bind(team)
        .fetch_one(&mut *transaction)
        .await?;
        Ok(Self {
            transaction,
            steps,
            team,
            version,
            now,
            opted_out,
            is_live: is_live || has_deletions,
            has_deletions,
            persons: vec![],
            by_uuid: HashMap::new(),
            by_id: HashMap::new(),
            ids: HashMap::new(),
            room: Room::default(),
            _turn: turn,
        })
    }

    pub(crate) async fn commit(mut self) -> Result<(), ApiError> {
        self.steps.next(&mut self.transaction).await;
        Ok(self.transaction.commit().await?)
    }

    /// Loads the persons of these distinct ids, and those with these uuids.
    pub(crate) async fn load(
        &mut self,
        distinct_ids: HashSet<String>,
        mut uuids: Vec<Uuid>,
        mut person_ids: Vec<i64>,
    ) -> Result<(), ApiError> {
        let (rows, unknown) = self.find_ids(distinct_ids).await?;
        person_ids.extend(rows.iter().map(|(_, person, _)| *person));
        // A copied person can have the uuid of a distinct id that it does not have.
        uuids.extend(unknown.iter().map(|id| person_uuid(self.team, id)));
        self.load_rows(rows, uuids, person_ids).await
    }

    /// `needs` has the distinct ids of each change, and how much it can add to its person. Loads
    /// the persons of as many of the first ones as fit into `most` bytes, and at least of one.
    /// Returns how many.
    pub(crate) async fn load_first(
        &mut self,
        needs: &[Need<'_>],
        most: usize,
    ) -> Result<usize, ApiError> {
        let ids = needs.iter().flat_map(|need| &need.ids);
        let ids = ids.map(|id| (*id).to_owned()).collect();
        let (mut rows, unknown) = self.find_ids(ids).await?;
        let mut uuids: Vec<_> = unknown
            .iter()
            .map(|id| person_uuid(self.team, id))
            .collect();
        let mut person_ids: Vec<_> = rows.iter().map(|(_, person, _)| *person).collect();
        person_ids.sort_unstable();
        person_ids.dedup();
        let mut first = needs.len();
        if first > 1 && person_ids.len() + uuids.len() > 1 {
            // Not the size on the disk: some text needs a hundred times less there.
            self.steps.next(&mut self.transaction).await;
            let sizes = AssertSqlSafe(format!(
                "SELECT id, uuid, {TEXT_SIZE} FROM persons
                 WHERE team_id = $1 AND id = ANY($2)
                 UNION ALL
                 SELECT id, uuid, {TEXT_SIZE} FROM persons
                 WHERE team_id = $1 AND uuid = ANY($3) AND id <> ALL($2)"
            ));
            let sizes: Vec<(i64, Uuid, i64)> = sqlx::query_as(sizes)
                .bind(self.team)
                .bind(&person_ids)
                .bind(&uuids)
                .fetch_all(&mut *self.transaction)
                .await?;
            let all: i64 = sizes.iter().map(|(_, _, size)| *size).sum();
            let added: usize = needs.iter().map(|need| need.adds).sum();
            if all as usize + added > most {
                let by_uuid: HashMap<_, _> = sizes.iter().map(|size| (size.1, size.0)).collect();
                let size_of: HashMap<_, _> = sizes.iter().map(|size| (size.0, size.2)).collect();
                let owners: HashMap<_, _> =
                    rows.iter().map(|row| (row.0.as_str(), row.1)).collect();
                let mut seen = HashSet::new();
                let mut total = 0;
                first = 0;
                for need in needs {
                    total += need.adds;
                    for id in &need.ids {
                        let copied = || by_uuid.get(&person_uuid(self.team, id)).copied();
                        let person = owners.get(id).copied().or_else(copied);
                        let new = person.filter(|person| seen.insert(*person));
                        let size = new.and_then(|person| size_of.get(&person));
                        total += size.map_or(0, |size| *size as usize);
                    }
                    if first > 0 && total > most {
                        break;
                    }
                    first += 1;
                }
                let chosen = needs[..first].iter().flat_map(|need| &need.ids);
                let chosen: HashSet<_> = chosen.copied().collect();
                rows.retain(|(id, _, _)| chosen.contains(id.as_str()));
                person_ids = rows.iter().map(|(_, person, _)| *person).collect();
                let unknown = unknown.iter().filter(|id| chosen.contains(id.as_str()));
                uuids = unknown.map(|id| person_uuid(self.team, id)).collect();
            }
        }
        self.load_rows(rows, uuids, person_ids).await?;
        Ok(first)
    }

    /// Forgets what is saved, to go on with other persons. They get a higher version: the
    /// same person can be changed again.
    pub(crate) async fn next_part(&mut self) -> Result<(), ApiError> {
        self.persons.clear();
        self.by_uuid.clear();
        self.by_id.clear();
        self.ids.clear();
        self.steps.next(&mut self.transaction).await;
        self.version = sqlx::query_scalar(
            "UPDATE person_versions SET last_version = last_version + 1 WHERE team_id = $1
             RETURNING last_version",
        )
        .bind(self.team)
        .fetch_one(&mut *self.transaction)
        .await?;
        Ok(())
    }

    /// The rows of these distinct ids, and those that have none.
    async fn find_ids(
        &mut self,
        distinct_ids: HashSet<String>,
    ) -> Result<(Vec<IdRow>, HashSet<String>), ApiError> {
        let mut unknown = distinct_ids;
        let mut rows: Vec<IdRow> = vec![];
        if !unknown.is_empty() {
            self.steps.next(&mut self.transaction).await;
            let ids: Vec<_> = unknown.iter().collect();
            rows = sqlx::query_as(
                "SELECT distinct_id, person_id, version FROM person_distinct_ids
                 WHERE team_id = $1 AND distinct_id = ANY($2)",
            )
            .bind(self.team)
            .bind(ids)
            .fetch_all(&mut *self.transaction)
            .await?;
        }
        for (distinct_id, _, _) in &rows {
            unknown.remove(distinct_id);
        }
        Ok((rows, unknown))
    }

    async fn load_rows(
        &mut self,
        rows: Vec<IdRow>,
        uuids: Vec<Uuid>,
        mut person_ids: Vec<i64>,
    ) -> Result<(), ApiError> {
        person_ids.sort_unstable();
        person_ids.dedup();
        if person_ids.is_empty() && uuids.is_empty() {
            return Ok(());
        }
        self.steps.next(&mut self.transaction).await;
        let persons: Vec<PersonRow> = sqlx::query_as(
            "SELECT id, uuid, created_at, is_identified, version, properties::text FROM persons
             WHERE team_id = $1 AND id = ANY($2)
             UNION ALL
             SELECT id, uuid, created_at, is_identified, version, properties::text FROM persons
             WHERE team_id = $1 AND uuid = ANY($3) AND id <> ALL($2)",
        )
        .bind(self.team)
        .bind(&person_ids)
        .bind(uuids)
        .fetch_all(&mut *self.transaction)
        .await?;
        for (id, uuid, created_at, is_identified, version, properties) in persons {
            let index = self.add(Person {
                id: Some(id),
                uuid,
                created_at,
                is_identified,
                version,
                properties: serde_json::from_str(&properties).map_err(ApiError::internal)?,
                size: 0,
                shown: None,
                changed: false,
                merged_into: None,
                absorbed: vec![],
            });
            self.by_id.insert(id, index);
        }
        for (distinct_id, person, version) in rows {
            let person = self.by_id.get(&person).copied();
            let person = person.ok_or_else(|| ApiError::internal("a distinct id has no person"))?;
            let entry = DistinctId {
                person,
                stored: Some(version),
                imported: None,
            };
            self.ids.insert(distinct_id, entry);
        }
        Ok(())
    }

    fn add(&mut self, mut person: Person) -> usize {
        person.size = size_all(&person.properties);
        let index = self.persons.len();
        self.by_uuid.insert(person.uuid, index);
        self.persons.push(person);
        index
    }

    /// The person that this one is now.
    fn root(&mut self, mut index: usize) -> usize {
        while let Some(next) = self.persons[index].merged_into {
            // Halve the path, so that long chains stay cheap.
            let after = self.persons[next].merged_into.unwrap_or(next);
            self.persons[index].merged_into = Some(after);
            index = after;
        }
        index
    }

    fn find(&mut self, distinct_id: &str) -> Option<usize> {
        let index = self.ids.get(distinct_id)?.person;
        Some(self.root(index))
    }

    /// Like [`find`](Self::find). Also gives an id to the person that has its uuid.
    fn claim(&mut self, distinct_id: &str) -> Option<usize> {
        if let Some(index) = self.find(distinct_id) {
            return Some(index);
        }
        let index = *self.by_uuid.get(&person_uuid(self.team, distinct_id))?;
        self.attach(distinct_id, index);
        Some(self.root(index))
    }

    fn attach(&mut self, distinct_id: &str, person: usize) {
        let entry = DistinctId {
            person,
            stored: None,
            imported: None,
        };
        self.ids.insert(distinct_id.to_owned(), entry);
    }

    pub(crate) fn by_id(&self, id: i64) -> Option<usize> {
        self.by_id.get(&id).copied()
    }

    pub(crate) fn by_uuid(&self, uuid: Uuid) -> Option<usize> {
        self.by_uuid.get(&uuid).copied()
    }

    pub(crate) fn row_id(&self, person: usize) -> Option<i64> {
        self.persons[person].id
    }

    pub(crate) fn uuid(&self, person: usize) -> Uuid {
        self.persons[person].uuid
    }

    /// The change must be clean: see [`clean_change`]. If it is not read, it is too large for that.
    pub(crate) fn apply(&mut self, change: &PersonChange) -> PersonResult {
        let own = change.distinct_id.as_str();
        let known = self.persons.len();
        if !change.process || is_long(own) {
            return self.unprocessed(change);
        }
        let mut refused = None;
        let mut identified = change.identify && !is_illegal(own);
        if let Some(merge) = change.merge.as_ref().filter(|merge| merge.source != own) {
            if is_illegal(own) || is_illegal(&merge.source) {
                refused = Some(MergeRefusal::IllegalId);
                identified = false;
            } else {
                // Also if the source turns out to be identified, as in PostHog.
                identified = true;
                refused = self.identify(change, &merge.source, merge.kind);
            }
        }
        let person = self.find_or_create(change);
        let is_new = self.persons.len() > known;
        if identified && !self.persons[person].is_identified {
            self.persons[person].is_identified = true;
            self.persons[person].changed = true;
        }
        let forced = is_new || change.identify || change.merge.is_some() || change.force;
        let too_large = change.unread.is_some() || self.update(person, change, forced);
        if is_new {
            // The event cannot choose it.
            let creator = Value::from(change.event_uuid.to_string());
            if self.persons[person].properties.get(CREATOR) != Some(&creator) {
                self.properties(person).insert(CREATOR.into(), creator);
                self.persons[person].size = size_all(&self.persons[person].properties);
            }
        }
        PersonResult {
            refused,
            too_large,
            ..self.show(person)
        }
    }

    fn identify(
        &mut self,
        change: &PersonChange,
        source_id: &str,
        kind: MergeKind,
    ) -> Option<MergeRefusal> {
        let own = change.distinct_id.as_str();
        match (self.claim(source_id), self.claim(own)) {
            (Some(source), Some(target)) if source != target => {
                if self.persons[source].is_identified && kind == MergeKind::Safe {
                    return Some(MergeRefusal::SourceIdentified);
                }
                self.merge(source, target, |_, is_missing| is_missing);
            }
            (Some(_), Some(_)) => {}
            // Or a new user of a shared device would get the account of the last one.
            (Some(source), None)
                if self.persons[source].is_identified && kind == MergeKind::Safe =>
            {
                self.find_or_create(change);
                return Some(MergeRefusal::SourceIdentified);
            }
            (Some(source), None) => self.attach(own, source),
            (None, _) => {
                let target = self.find_or_create(change);
                self.attach(source_id, target);
            }
        }
        None
    }

    fn unprocessed(&mut self, change: &PersonChange) -> PersonResult {
        let (person_id, created_at, forced) = match self.find(&change.distinct_id) {
            Some(person) => {
                let person = &self.persons[person];
                // A minute for events that were on their way when it was made.
                let is_later = change.timestamp > person.created_at + TimeDelta::minutes(1);
                (person.uuid, person.created_at, is_later && !self.opted_out)
            }
            // PostHog's mark for a person that does not exist.
            None => {
                let created_at = DateTime::from_timestamp(5, 0).unwrap_or_default();
                (
                    person_uuid(self.team, &change.distinct_id),
                    created_at,
                    false,
                )
            }
        };
        PersonResult {
            person_id,
            created_at,
            properties: Arc::default(),
            mode: if forced {
                PersonMode::ForceUpgrade
            } else {
                PersonMode::Propertyless
            },
            refused: None,
            too_large: false,
        }
    }

    /// The person as it is, without applying the change.
    pub(crate) fn as_it_is(&mut self, change: &PersonChange) -> PersonResult {
        match self.find(&change.distinct_id) {
            Some(person) if change.process => self.show(person),
            _ => self.unprocessed(change),
        }
    }

    fn show(&mut self, person: usize) -> PersonResult {
        let is_full = self.room.is_full();
        let person = &mut self.persons[person];
        let properties = match &person.shown {
            Some(shown) if is_full || Arc::ptr_eq(shown, &person.properties) => shown.clone(),
            _ => self.room.show(&person.properties, person.size),
        };
        person.shown = Some(properties.clone());
        PersonResult {
            person_id: person.uuid,
            created_at: person.created_at,
            properties,
            mode: PersonMode::Full,
            refused: None,
            too_large: false,
        }
    }

    fn find_or_create(&mut self, change: &PersonChange) -> usize {
        if let Some(person) = self.claim(&change.distinct_id) {
            return person;
        }
        let creator = (CREATOR.to_owned(), change.event_uuid.to_string().into());
        let person = self.add(Person {
            id: None,
            uuid: person_uuid(self.team, &change.distinct_id),
            created_at: change.timestamp,
            is_identified: false,
            version: 0,
            properties: Arc::new(Properties::from_iter([creator])),
            size: 0,
            shown: None,
            changed: true,
            merged_into: None,
            absorbed: vec![],
        });
        self.attach(&change.distinct_id, person);
        person
    }

    /// For changing. Copies them if a result has them.
    fn properties(&mut self, person: usize) -> &mut Properties {
        Arc::make_mut(&mut self.persons[person].properties)
    }

    /// Returns true if the properties would be too large. Then none is changed.
    pub(crate) fn update(&mut self, person: usize, change: &PersonChange, forced: bool) -> bool {
        let before = &self.persons[person];
        let gone = change.unset.iter().map(String::as_str);
        let gone: HashSet<_> = gone
            .filter(|key| before.properties.contains_key(*key))
            .collect();
        let mut size = before.size;
        let mut is_worth_it = forced || !gone.is_empty();
        let mut changes: Vec<(&String, &Value)> = vec![];
        for (key, value) in &change.set_once {
            if !before.properties.contains_key(key) && !change.set.contains_key(key) {
                is_worth_it |= !is_volatile(key);
                size += size_of(key, value);
                changes.push((key, value));
            }
        }
        for (key, value) in &change.set {
            let old = before.properties.get(key);
            if old != Some(value) && !gone.contains(key.as_str()) {
                is_worth_it |= old.is_none() || !is_volatile(key);
                size += size_of(key, value);
                size -= old.map_or(0, |old| size_of(key, old));
                changes.push((key, value));
            }
        }
        for key in &gone {
            size -= before
                .properties
                .get(*key)
                .map_or(0, |old| size_of(key, old));
        }
        if changes.is_empty() && gone.is_empty() {
            return false;
        }
        if size > MAX_PROPERTIES_BYTES {
            // Too large already, from before we had the limit.
            if before.size > MAX_PROPERTIES_BYTES {
                trim(self.properties(person), |_| true);
                self.persons[person].size = size_all(&self.persons[person].properties);
                self.persons[person].changed = true;
            }
            return true;
        }
        let properties = self.properties(person);
        for (key, value) in changes {
            properties.insert(key.clone(), value.clone());
        }
        for key in gone {
            properties.remove(key);
        }
        let person = &mut self.persons[person];
        person.size = size;
        person.changed |= is_worth_it;
        false
    }

    /// `takes` says if the target gets a property of the source. Its second argument
    /// is true if the target does not have it.
    fn merge(&mut self, source: usize, target: usize, takes: impl Fn(&str, bool) -> bool) {
        let old = &mut self.persons[source];
        old.merged_into = Some(target);
        let created_at = old.created_at;
        let theirs = old.properties.clone();
        let absorbed = std::mem::take(&mut old.absorbed);
        let ours = self.properties(target);
        let mut taken = HashSet::new();
        for (key, value) in theirs.iter() {
            let is_missing = !ours.contains_key(key);
            if takes(key, is_missing) {
                ours.insert(key.clone(), value.clone());
                if is_missing {
                    taken.insert(key.as_str());
                }
            }
        }
        let size = limit(ours, &taken);
        let person = &mut self.persons[target];
        person.size = size;
        person.created_at = person.created_at.min(created_at);
        person.changed = true;
        person.absorbed.push(source);
        person.absorbed.extend(absorbed);
    }

    pub(crate) async fn history(
        &mut self,
        uuids: &[Uuid],
        distinct_ids: &HashSet<String>,
    ) -> Result<History, ApiError> {
        self.steps.next(&mut self.transaction).await;
        let merged: Vec<(Uuid, i64)> = sqlx::query_as(
            "SELECT uuid, person_id FROM merged_persons WHERE team_id = $1 AND uuid = ANY($2)",
        )
        .bind(self.team)
        .bind(uuids)
        .fetch_all(&mut *self.transaction)
        .await?;
        self.steps.next(&mut self.transaction).await;
        let deleted: Vec<(Uuid, DateTime<Utc>)> = sqlx::query_as(
            "SELECT person_uuid, max(requested_at) FROM person_deletions
             WHERE team_id = $1 AND person_uuid = ANY($2) GROUP BY person_uuid",
        )
        .bind(self.team)
        .bind(uuids)
        .fetch_all(&mut *self.transaction)
        .await?;
        self.steps.next(&mut self.transaction).await;
        let detached = AssertSqlSafe(format!(
            "SELECT id, deleted_at, split_at IS NOT NULL FROM unnest($2::text[]) AS id
             JOIN detached_distinct_ids ON team_id = $1 AND id_hash = {ID_HASH}"
        ));
        let detached: Vec<(String, Option<DateTime<Utc>>, bool)> = sqlx::query_as(detached)
            .bind(self.team)
            .bind(distinct_ids.iter().collect::<Vec<_>>())
            .fetch_all(&mut *self.transaction)
            .await?;
        let split = detached.iter().filter(|(_, _, is_split)| *is_split);
        let split_ids = split.map(|(id, _, _)| id.clone()).collect();
        let deleted_ids = detached.into_iter();
        let deleted_ids = deleted_ids.filter_map(|(id, deleted, _)| Some((id, deleted?)));
        Ok(History {
            merged: merged.into_iter().collect(),
            deleted: deleted.into_iter().collect(),
            deleted_ids: deleted_ids.collect(),
            split_ids,
        })
    }

    /// Remembers for later imports that these ids left their person here.
    /// `column` is `deleted_at` or `split_at`.
    pub(crate) async fn detach(
        &mut self,
        column: &'static str,
        distinct_ids: &[String],
    ) -> Result<(), ApiError> {
        let insert = AssertSqlSafe(format!(
            "INSERT INTO detached_distinct_ids (team_id, id_hash, {column})
             SELECT $1, {ID_HASH}, $3 FROM unnest($2::text[]) AS id
             ON CONFLICT (team_id, id_hash) DO UPDATE SET {column} = excluded.{column}"
        ));
        sqlx::query(insert)
            .bind(self.team)
            .bind(distinct_ids)
            .bind(self.now)
            .execute(&mut *self.transaction)
            .await?;
        Ok(())
    }

    /// If an import of this person would find one here.
    pub(crate) fn knows(&self, uuid: Uuid, merged: &HashMap<Uuid, i64>) -> bool {
        self.by_uuid.contains_key(&uuid) || merged.contains_key(&uuid)
    }

    /// The person must be clean: see [`clean_import`]. `merged` has the persons that
    /// were merged away before. `returns`: it was deleted here in an earlier life.
    pub(crate) fn import(
        &mut self,
        new: ImportedPerson,
        merged: &HashMap<Uuid, i64>,
        returns: bool,
        report: &mut ImportReport,
    ) {
        let merged = merged.get(&new.uuid).and_then(|id| self.by_id(*id));
        let known = self.by_uuid(new.uuid).or(merged);
        let person = if let Some(known) = known {
            report.updated += 1;
            let known = self.root(known);
            self.refresh(known, &new);
            known
        } else {
            report.created += 1;
            self.add(Person {
                id: None,
                uuid: new.uuid,
                created_at: new.created_at,
                is_identified: new.is_identified,
                version: new.version.clamp(0, self.version),
                properties: Arc::new(new.properties),
                size: 0,
                shown: None,
                // Otherwise the old deletion has the higher version.
                changed: returns,
                merged_into: None,
                absorbed: vec![],
            })
        };
        for (distinct_id, version) in new.distinct_ids {
            let version = version.clamp(0, self.version);
            let Some(other) = self.find(&distinct_id) else {
                self.attach(&distinct_id, person);
                if let Some(id) = self.ids.get_mut(&distinct_id) {
                    id.imported = Some(version);
                }
                continue;
            };
            if let Some(id) = self.ids.get_mut(&distinct_id) {
                id.imported = id.imported.max(Some(version));
            }
            if other != person {
                report.merged += 1;
                // Its values are newer than the copied ones, except the first ones.
                self.merge(other, person, |key, is_missing| {
                    is_missing || !is_first_value(key)
                });
                let is_identified = self.persons[other].is_identified;
                self.persons[person].is_identified |= is_identified;
            }
        }
    }

    /// Lets `change` work on the properties. It says whether they changed, and something
    /// else that is returned.
    pub(crate) fn revise(
        &mut self,
        person: usize,
        change: impl FnOnce(&mut Properties) -> (bool, bool),
    ) -> bool {
        let person = self.root(person);
        let properties = self.properties(person);
        let (changed, other) = change(properties);
        if changed {
            let size = size_all(properties);
            self.persons[person].size = size;
            self.persons[person].changed = true;
        }
        other
    }

    /// Adds what a copy knows more about a person that is here already.
    fn refresh(&mut self, person: usize, copy: &ImportedPerson) {
        let ours = &self.persons[person];
        let news: Vec<_> = copy
            .properties
            .iter()
            .filter(|(key, value)| match ours.properties.get(*key) {
                None => true,
                Some(ours) => is_first_value(key) && ours != *value,
            })
            .collect();
        if !news.is_empty() {
            let mut added = HashSet::new();
            let properties = self.properties(person);
            for (key, value) in news {
                if properties.insert(key.clone(), value.clone()).is_none() {
                    added.insert(key.as_str());
                }
            }
            let size = limit(properties, &added);
            self.persons[person].size = size;
            self.persons[person].changed = true;
        }
        let person = &mut self.persons[person];
        if copy.created_at < person.created_at {
            person.created_at = copy.created_at;
            person.changed = true;
        }
        if copy.is_identified && !person.is_identified {
            person.is_identified = true;
            person.changed = true;
        }
    }

    /// Writes everything that changed.
    pub(crate) async fn save(&mut self) -> Result<(), ApiError> {
        let mut outbox = Outbox::default();
        self.insert_persons(&mut outbox).await?;
        self.move_rows(&mut outbox).await?;
        self.write_ids(&mut outbox).await?;
        self.update_persons(&mut outbox).await?;
        self.enqueue(outbox).await
    }

    async fn insert_persons(&mut self, outbox: &mut Outbox) -> Result<(), ApiError> {
        let (team, version) = (self.team, self.version);
        let new = |person: &&Person| person.id.is_none() && person.merged_into.is_none();
        let new: Vec<_> = self.persons.iter().filter(new).collect();
        if new.is_empty() {
            return Ok(());
        }
        let mut texts = Vec::with_capacity(new.len());
        let mut versions = Vec::with_capacity(new.len());
        for person in &new {
            let text = serde_json::to_string(&*person.properties).map_err(ApiError::internal)?;
            // A copied row keeps its version.
            let version = if person.changed {
                version
            } else {
                person.version
            };
            outbox.add("person", person_row(team, person, &text, version));
            texts.push(text);
            versions.push(version);
        }
        self.steps.next(&mut self.transaction).await;
        let rows: Vec<(Uuid, i64)> = sqlx::query_as(
            "WITH known AS (DELETE FROM merged_persons WHERE team_id = $1 AND uuid = ANY($2))
             INSERT INTO persons (team_id, uuid, created_at, is_identified, version, properties)
             SELECT $1, uuid, created_at, is_identified, version, properties::jsonb
             FROM unnest($2::uuid[], $3::timestamptz[], $4::bool[], $5::bigint[], $6::text[])
                 AS new (uuid, created_at, is_identified, version, properties)
             RETURNING uuid, id",
        )
        .bind(team)
        .bind(new.iter().map(|person| person.uuid).collect::<Vec<_>>())
        .bind(
            new.iter()
                .map(|person| person.created_at)
                .collect::<Vec<_>>(),
        )
        .bind(
            new.iter()
                .map(|person| person.is_identified)
                .collect::<Vec<_>>(),
        )
        .bind(versions)
        .bind(texts)
        .fetch_all(&mut *self.transaction)
        .await?;
        for (uuid, id) in rows {
            if let Some(&index) = self.by_uuid.get(&uuid) {
                let person = &mut self.persons[index];
                (person.id, person.changed) = (Some(id), false);
            }
        }
        Ok(())
    }

    /// Moves what belongs to merged persons, and deletes them.
    async fn move_rows(&mut self, outbox: &mut Outbox) -> Result<(), ApiError> {
        let (team, version) = (self.team, self.version);
        // The order says who wins if several have a row.
        let (mut old, mut old_uuids) = (vec![], vec![]);
        let (mut new, mut new_uuids) = (vec![], vec![]);
        for target in self
            .persons
            .iter()
            .filter(|person| person.merged_into.is_none())
        {
            for &index in &target.absorbed {
                let source = &self.persons[index];
                // Those without a row were made in this call.
                old.push(source.id);
                old_uuids.push(source.uuid);
                new.push(target.id);
                new_uuids.push(target.uuid);
                if source.id.is_some() {
                    outbox.add("person", deleted_person_row(team, source.uuid, version));
                }
            }
        }
        if old.is_empty() {
            return Ok(());
        }
        // Whoever adds an override for a person at this moment holds a lock on it.
        // Afterwards nobody can add one, and the statements below see them all. The
        // targets too: someone who adds one for both would wait for us and we for them.
        self.steps.next(&mut self.transaction).await;
        sqlx::query(
            "SELECT FROM persons WHERE team_id = $1 AND id = ANY($2) ORDER BY id FOR UPDATE",
        )
        .bind(team)
        .bind(old.iter().chain(&new).copied().collect::<Vec<_>>())
        .execute(&mut *self.transaction)
        .await?;
        self.steps.next(&mut self.transaction).await;
        sqlx::query(
            "WITH pairs AS (
                 SELECT * FROM unnest($2::bigint[], $3::uuid[], $4::bigint[], $5::uuid[])
                     WITH ORDINALITY AS pair (old, old_uuid, new, new_uuid, rank)
             ), ids AS (
                 UPDATE person_distinct_ids AS id
                 SET person_id = pairs.new, version = $6
                 FROM pairs WHERE id.team_id = $1 AND id.person_id = pairs.old
                 RETURNING id.distinct_id, pairs.new_uuid
             ), overrides AS (
                 INSERT INTO person_outbox (kind, payload)
                 SELECT 'override', jsonb_build_object('team_id', $1, 'distinct_id', distinct_id,
                     'person_id', new_uuid, 'version', $6::bigint, 'is_deleted', 0)
                 FROM ids
             ), flags AS (
                 DELETE FROM flag_hash_key_overrides AS flag USING pairs
                 WHERE flag.team_id = $1 AND flag.person_id = pairs.old
                 RETURNING flag.flag_key, flag.hash_key, pairs.new, pairs.rank
             ), moved_flags AS (
                 INSERT INTO flag_hash_key_overrides (team_id, person_id, flag_key, hash_key)
                 SELECT DISTINCT ON (new, flag_key) $1, new, flag_key, hash_key
                 FROM flags WHERE hash_key <> '$posthog_cookieless'
                 ORDER BY new, flag_key, rank
                 ON CONFLICT (team_id, person_id, flag_key)
                 DO UPDATE SET hash_key = excluded.hash_key
                 WHERE flag_hash_key_overrides.hash_key = '$posthog_cookieless'
             ), members AS (
                 DELETE FROM static_cohort_members AS member USING pairs
                 WHERE member.team_id = $1 AND member.person_uuid = pairs.old_uuid
                 RETURNING member.cohort_id, pairs.new_uuid
             ), moved_members AS (
                 INSERT INTO static_cohort_members (cohort_id, team_id, person_uuid)
                 SELECT DISTINCT cohort_id, $1, new_uuid FROM members
                 ON CONFLICT DO NOTHING
             ), known AS (
                 UPDATE merged_persons AS known SET person_id = pairs.new
                 FROM pairs WHERE known.team_id = $1 AND known.person_id = pairs.old
                     AND known.uuid <> ALL($3)
             )
             INSERT INTO merged_persons (team_id, uuid, person_id)
             SELECT $1, old_uuid, new FROM pairs
             ON CONFLICT (team_id, uuid) DO UPDATE SET person_id = excluded.person_id",
        )
        .bind(team)
        .bind(&old)
        .bind(old_uuids)
        .bind(new)
        .bind(new_uuids)
        .bind(version)
        .execute(&mut *self.transaction)
        .await?;
        self.steps.next(&mut self.transaction).await;
        sqlx::query("DELETE FROM persons WHERE team_id = $1 AND id = ANY($2)")
            .bind(team)
            .bind(old)
            .execute(&mut *self.transaction)
            .await?;
        Ok(())
    }

    async fn write_ids(&mut self, outbox: &mut Outbox) -> Result<(), ApiError> {
        let (team, version) = (self.team, self.version);
        let (mut new, mut owners, mut versions) = (vec![], vec![], vec![]);
        let (mut raised, mut raised_to) = (vec![], vec![]);
        let ids = std::mem::take(&mut self.ids);
        for (distinct_id, id) in &ids {
            if let Some(stored) = id.stored {
                if let Some(imported) = id.imported.filter(|imported| *imported > stored) {
                    raised.push(distinct_id);
                    raised_to.push(imported);
                }
                continue;
            }
            let person = self.root(id.person);
            let is_moved = person != id.person;
            // Earlier events of this id can have the uuid that is made from it, if
            // they had no person, or the person before a merge in this call.
            let uuid = self.persons[person].uuid;
            let can_have_events = self.is_live || id.imported.is_none();
            let is_needed = is_moved || can_have_events && uuid != person_uuid(team, distinct_id);
            let version = match id.imported {
                Some(copied) if !is_moved && !(is_needed && self.has_deletions) => copied,
                _ => version,
            };
            if is_needed {
                let row = override_row(team, distinct_id, uuid, version, false);
                outbox.add("override", row);
            }
            new.push(distinct_id);
            owners.push(self.persons[person].id);
            versions.push(version);
        }
        if !new.is_empty() {
            self.steps.next(&mut self.transaction).await;
            sqlx::query(
                "INSERT INTO person_distinct_ids (team_id, distinct_id, person_id, version)
                 SELECT $1, * FROM unnest($2::text[], $3::bigint[], $4::bigint[])",
            )
            .bind(team)
            .bind(new)
            .bind(owners)
            .bind(versions)
            .execute(&mut *self.transaction)
            .await?;
        }
        if !raised.is_empty() {
            self.steps.next(&mut self.transaction).await;
            sqlx::query(
                "UPDATE person_distinct_ids AS id SET version = greatest(id.version, new.version)
                 FROM unnest($2::text[], $3::bigint[]) AS new (distinct_id, version)
                 WHERE id.team_id = $1 AND id.distinct_id = new.distinct_id",
            )
            .bind(team)
            .bind(raised)
            .bind(raised_to)
            .execute(&mut *self.transaction)
            .await?;
        }
        Ok(())
    }

    async fn update_persons(&mut self, outbox: &mut Outbox) -> Result<(), ApiError> {
        let (team, version) = (self.team, self.version);
        let changed = |person: &&Person| person.changed && person.merged_into.is_none();
        let changed: Vec<_> = self.persons.iter().filter(changed).collect();
        if changed.is_empty() {
            return Ok(());
        }
        let mut texts = Vec::with_capacity(changed.len());
        let mut versions = Vec::with_capacity(changed.len());
        for person in &changed {
            let text = serde_json::to_string(&*person.properties).map_err(ApiError::internal)?;
            outbox.add("person", person_row(team, person, &text, version));
            texts.push(text);
            versions.push(version);
        }
        self.steps.next(&mut self.transaction).await;
        sqlx::query(
            "UPDATE persons AS person SET created_at = new.created_at, version = new.version,
                 is_identified = new.is_identified, properties = new.properties::jsonb
             FROM unnest($2::bigint[], $3::timestamptz[], $4::bool[], $5::bigint[], $6::text[])
                 AS new (id, created_at, is_identified, version, properties)
             WHERE person.team_id = $1 AND person.id = new.id",
        )
        .bind(team)
        .bind(changed.iter().map(|person| person.id).collect::<Vec<_>>())
        .bind(
            changed
                .iter()
                .map(|person| person.created_at)
                .collect::<Vec<_>>(),
        )
        .bind(
            changed
                .iter()
                .map(|person| person.is_identified)
                .collect::<Vec<_>>(),
        )
        .bind(versions)
        .bind(texts)
        .execute(&mut *self.transaction)
        .await?;
        Ok(())
    }

    pub(crate) async fn enqueue(&mut self, outbox: Outbox) -> Result<(), ApiError> {
        if outbox.kinds.is_empty() {
            return Ok(());
        }
        self.steps.next(&mut self.transaction).await;
        sqlx::query(
            "INSERT INTO person_outbox (kind, payload)
             SELECT kind, payload::jsonb FROM unnest($1::text[], $2::text[]) AS row (kind, payload)",
        )
        .bind(outbox.kinds)
        .bind(outbox.rows)
        .execute(&mut *self.transaction)
        .await?;
        Ok(())
    }
}

/// Makes the properties small enough, if possible without those that were there
/// before `added` came. Returns the size.
fn limit(properties: &mut Properties, added: &HashSet<&str>) -> usize {
    if size_all(properties) > MAX_PROPERTIES_BYTES {
        trim(properties, |key| added.contains(key));
    }
    if size_all(properties) > MAX_PROPERTIES_BYTES {
        trim(properties, |_| true);
    }
    size_all(properties)
}

/// Rows for ClickHouse, as it reads them in the format `JSONEachRow`.
#[derive(Default)]
pub(crate) struct Outbox {
    kinds: Vec<&'static str>,
    rows: Vec<String>,
}

impl Outbox {
    /// The kind says which table it is for.
    pub(crate) fn add(&mut self, kind: &'static str, row: String) {
        self.kinds.push(kind);
        self.rows.push(row);
    }
}

/// What a change needs to be applied.
pub(crate) struct Need<'a> {
    /// The distinct ids of its persons.
    pub ids: Vec<&'a str>,
    /// Bytes that it can add to them, counted as in [`TEXT_SIZE`]. Only for large changes.
    pub adds: usize,
}

/// About what the properties of a row take in memory, divided by [`WEIGHT`], and at least their
/// text. They are not read for it. With `OFFSET 0` the text is made only once.
///
/// [`WEIGHT`]: crate::text::WEIGHT
pub(crate) const TEXT_SIZE: &str = "(SELECT octet_length(text)
    + 49 * (octet_length(text) - octet_length(replace(text, '{', '')))
    + 10 * (octet_length(text) - octet_length(replace(text, '[', '')))
    FROM (SELECT properties::text OFFSET 0) AS row (text))::bigint";

pub(crate) fn clean_change(change: PersonChange) -> PersonChange {
    let mut merge = change.merge;
    if let Some(merge) = &mut merge {
        merge.source = clean(&merge.source);
    }
    PersonChange {
        distinct_id: clean(&change.distinct_id),
        timestamp: clean_time(change.timestamp),
        merge,
        set: clean_all(change.set),
        set_once: clean_all(change.set_once),
        unset: change.unset.iter().map(|key| clean(key)).collect(),
        ..change
    }
}

pub(crate) fn clean_import(person: ImportedPerson) -> ImportedPerson {
    let mut properties = clean_all(person.properties);
    if size_all(&properties) > MAX_PROPERTIES_BYTES {
        trim(&mut properties, |_| true);
    }
    let ids = person.distinct_ids.into_iter();
    let ids = ids.map(|(id, version)| (clean(&id), version));
    ImportedPerson {
        created_at: clean_time(person.created_at),
        properties,
        distinct_ids: ids.filter(|(id, _)| !is_long(id)).collect(),
        ..person
    }
}
