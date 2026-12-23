//! [`PersonStore`] in Postgres.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId};
use app_core::json::weight;
use app_core::persons::{
    GroupChange, ImportReport, ImportedPerson, MAX_PROPERTIES_BYTES, Person, PersonChange,
    PersonResult, PersonStore, Properties, Room, Unread,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use moka::future::Cache;
use serde_json::json;
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

use crate::results;
use crate::text::{WEIGHT, clean, clean_all, clean_time, is_illegal, is_long, size_all, size_of};
use crate::work::{
    Need, Outbox, PART_BYTES, PATIENT, Steps, TEXT_SIZE, Work, clean_change, clean_import,
    clickhouse_time,
};

const GROUP_TYPES: usize = 5;

/// Cheap to clone.
#[derive(Clone)]
pub struct PgPersons {
    pool: PgPool,
    /// Indexes of group types, which never change.
    types: Cache<(ProjectId, String), u8>,
    /// All types of projects that have no room for more, for a short time. Or each
    /// event with a sixth type would look for it again.
    full: Cache<ProjectId, Arc<HashMap<String, u8>>>,
    pub(crate) steps: Steps,
    /// See [`PART_BYTES`]. Tests have smaller ones.
    part_bytes: usize,
}

impl PgPersons {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            types: Cache::new(1_000),
            full: Cache::builder()
                .max_capacity(1_000)
                .time_to_live(Duration::from_secs(60))
                .build(),
            steps: Steps::default(),
            part_bytes: PART_BYTES,
        }
    }

    pub(crate) async fn begin(&self, team: TeamId) -> Result<Work, ApiError> {
        Work::begin(&self.pool, team, self.steps.clone(), PATIENT).await
    }
}

#[async_trait]
impl PersonStore for PgPersons {
    async fn apply(
        &self,
        team: TeamId,
        batch: &str,
        changes: Vec<PersonChange>,
    ) -> Result<Vec<PersonResult>, ApiError> {
        let mut room = Room::default();
        self.apply_within(team, batch, changes, &mut room).await
    }

    async fn apply_within(
        &self,
        team: TeamId,
        batch: &str,
        changes: Vec<PersonChange>,
        room: &mut Room,
    ) -> Result<Vec<PersonResult>, ApiError> {
        let changes: Vec<_> = changes.into_iter().map(clean_change).collect();
        let part_bytes = match room.is_careful {
            // Not less: it must not take so long that the process ends before it is done.
            true => (self.part_bytes / 8).max(1),
            false => self.part_bytes,
        };
        let mut work = self.begin(team).await?;
        work.room = room.clone();
        work.steps.next(&mut work.transaction).await;
        let stored: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT results FROM person_batches WHERE team_id = $1 AND token = $2",
        )
        .bind(team)
        .bind(batch)
        .fetch_optional(&mut *work.transaction)
        .await?;
        if let Some(stored) = stored {
            return again(work, &stored, &changes, part_bytes, room).await;
        }

        let needs: Vec<_> = changes.iter().map(needs).collect();
        let mut results = Vec::with_capacity(changes.len());
        let mut parts = Parts::new(part_bytes);
        while let Some(part) = parts.load(&mut work, &needs).await? {
            results.extend(changes[part].iter().map(|change| match change.unread {
                None => work.apply(change),
                Some(_) => work.apply(&clean_change(change.read())),
            }));
            work.save().await?;
        }
        let persons = work.room.hidden - room.hidden;
        *room = work.room.clone();
        if persons > 0 {
            tracing::warn!(%team, persons, "too many large persons, so some events do not show theirs");
        }
        let events = changes.iter().map(|change| change.event_uuid);
        let stored = results::encode(events, &results).map_err(ApiError::internal)?;
        work.steps.next(&mut work.transaction).await;
        sqlx::query(
            "INSERT INTO person_batches (team_id, token, results) VALUES ($1, $2, $3)
             ON CONFLICT (team_id) DO UPDATE SET token = excluded.token, results = excluded.results",
        )
        .bind(team)
        .bind(batch)
        .bind(stored)
        .execute(&mut *work.transaction)
        .await?;
        work.commit().await?;
        let too_large = results.iter().filter(|result| result.too_large).count();
        if too_large > 0 {
            tracing::warn!(%team, too_large, "person properties were over the limit");
        }
        Ok(results)
    }

    async fn import(
        &self,
        team: TeamId,
        persons: Vec<ImportedPerson>,
    ) -> Result<ImportReport, ApiError> {
        let mut report = ImportReport::default();
        let persons: Vec<_> = persons.into_iter().map(clean_import).collect();
        let uuids: Vec<_> = persons.iter().map(|person| person.uuid).collect();
        let mut work = self.begin(team).await?;
        let ids = persons.iter().flat_map(|person| &person.distinct_ids);
        let ids: HashSet<_> = ids.map(|(id, _)| id.clone()).collect();
        let history = work.history(&uuids, &ids).await?;
        work.load(ids, uuids, history.merged.values().copied().collect())
            .await?;
        for mut person in persons {
            let deleted = history.deleted.get(&person.uuid);
            // The person can have another uuid there.
            let ids = person.distinct_ids.iter();
            let mut deletions = ids
                .filter_map(|(id, _)| history.deleted_ids.get(id))
                .chain(deleted);
            // The same uuid and id can have a second life, if they returned.
            if deletions.any(|deleted| *deleted >= person.created_at) {
                report.skipped += 1;
                continue;
            }
            let ids: HashSet<_> = person.distinct_ids.iter().map(|(id, _)| id).collect();
            if ids.len() > 1 {
                let is_split = |id: &String| history.split_ids.contains(id);
                person.distinct_ids.retain(|(id, _)| !is_split(id));
                if person.distinct_ids.is_empty() && !work.knows(person.uuid, &history.merged) {
                    report.skipped += 1;
                    continue;
                }
            }
            work.import(person, &history.merged, deleted.is_some(), &mut report);
        }
        work.save().await?;
        work.commit().await?;
        Ok(report)
    }

    async fn apply_groups(&self, team: TeamId, changes: Vec<GroupChange>) -> Result<(), ApiError> {
        let changes = changes.into_iter().map(|change| GroupChange {
            key: clean(&change.key),
            timestamp: clean_time(change.timestamp),
            ..change
        });
        let is_usable = |change: &GroupChange| {
            !is_long(&change.key) && usize::from(change.type_index) < GROUP_TYPES
        };
        let changes: Vec<_> = changes.filter(is_usable).collect();
        if changes.is_empty() {
            return Ok(());
        }
        let mut by_group: BTreeMap<(u8, String), Vec<GroupChange>> = BTreeMap::new();
        for change in changes {
            let key = (change.type_index, change.key.clone());
            by_group.entry(key).or_default().push(change);
        }
        let mut work = self.begin(team).await?;
        let sizes = group_sizes(&mut work, by_group.keys()).await?;
        let mut left = by_group.into_iter().peekable();
        let mut is_first = true;
        while left.peek().is_some() {
            if !std::mem::take(&mut is_first) {
                work.next_part().await?;
            }
            let (mut part, mut total) = (vec![], 0);
            while let Some((key, changes)) = left.peek() {
                total += sizes.get(key).copied().unwrap_or(0);
                let unread = changes.iter().filter_map(|change| change.unread.as_ref());
                total += unread.map(|unread| weight(unread) / WEIGHT).sum::<usize>();
                if !part.is_empty() && total > self.part_bytes {
                    break;
                }
                part.extend(left.next());
            }
            let mut groups = load_groups(&mut work, part.iter().map(|(key, _)| key)).await?;
            for (key, changes) in part {
                let created_at = changes[0].timestamp.min(Utc::now());
                let group = groups
                    .entry(key)
                    .or_insert_with(|| Group::new(created_at, Properties::new()));
                // What was clean already stays as it is.
                group.set(changes.into_iter().map(|change| clean_all(change.read())));
            }
            save_groups(&mut work, groups).await?;
        }
        work.commit().await
    }

    async fn group_index(
        &self,
        project: ProjectId,
        group_type: &str,
    ) -> Result<Option<u8>, ApiError> {
        let group_type = clean(group_type);
        if is_long(&group_type) {
            return Ok(None);
        }
        let key = (project, group_type);
        if let Some(index) = self.types.get(&key).await {
            return Ok(Some(index));
        }
        if let Some(all) = self.full.get(&project).await {
            return Ok(all.get(&key.1).copied());
        }
        let index = match find_type(&self.pool, &key).await? {
            None => add_type(&self.pool, &key).await?,
            known => known,
        };
        if let Some(index) = index {
            self.types.insert(key, index).await;
        } else {
            let all = self.group_types(project).await?;
            if all.len() == GROUP_TYPES {
                let all = Arc::new(all.into_iter().collect());
                self.full.insert(project, all).await;
            }
        }
        Ok(index)
    }

    async fn group_types(&self, project: ProjectId) -> Result<Vec<(String, u8)>, ApiError> {
        let types: Vec<(String, i16)> = sqlx::query_as(
            "SELECT group_type, type_index FROM group_types WHERE project_id = $1
             ORDER BY type_index",
        )
        .bind(project)
        .fetch_all(&self.pool)
        .await?;
        let types = types.into_iter();
        Ok(types.map(|(name, index)| (name, index as u8)).collect())
    }

    async fn person(&self, team: TeamId, distinct_id: &str) -> Result<Option<Person>, ApiError> {
        let row: Option<(
            i64,
            Uuid,
            DateTime<Utc>,
            bool,
            sqlx::types::Json<Properties>,
        )> = sqlx::query_as(
            "SELECT person.id, uuid, created_at, is_identified, properties
                 FROM person_distinct_ids AS id
                 JOIN persons AS person ON person.id = id.person_id
                 WHERE id.team_id = $1 AND id.distinct_id = $2 AND person.team_id = $1",
        )
        .bind(team)
        .bind(clean(distinct_id))
        .fetch_optional(&self.pool)
        .await?;
        let person = |(id, uuid, created_at, is_identified, properties)| Person {
            id,
            uuid,
            created_at,
            is_identified,
            properties: sqlx::types::Json::<Properties>::into_inner(properties),
        };
        Ok(row.map(person))
    }

    async fn group_properties(
        &self,
        team: TeamId,
        type_index: u8,
        key: &str,
    ) -> Result<Option<Properties>, ApiError> {
        let properties: Option<sqlx::types::Json<Properties>> = sqlx::query_scalar(
            "SELECT properties FROM groups
             WHERE team_id = $1 AND type_index = $2 AND group_key = $3",
        )
        .bind(team)
        .bind(i16::from(type_index))
        .bind(clean(key))
        .fetch_optional(&self.pool)
        .await?;
        Ok(properties.map(sqlx::types::Json::into_inner))
    }
}

/// The distinct ids whose persons a change needs.
fn needs(change: &PersonChange) -> Need<'_> {
    let source = change.merge.as_ref().filter(|_| change.process);
    let source = source.map(|merge| merge.source.as_str());
    let source = source.filter(|source| !is_illegal(source));
    let own = Some(change.distinct_id.as_str()).filter(|id| !is_long(id));
    let adds = match &change.unread {
        Some(Unread::Text { set, set_once, .. }) => weight(set) + weight(set_once),
        _ => 0,
    };
    Need {
        ids: own.into_iter().chain(source).collect(),
        adds: adds / WEIGHT,
    }
}

/// Goes through the changes of a call without having the properties of too many persons
/// in memory. Each part begins with what the one before has saved.
struct Parts {
    most: usize,
    done: usize,
    /// How many changes to look at. After the first part about as many as will fit, or
    /// the sizes of the last ones would be asked for again and again.
    window: usize,
}

impl Parts {
    fn new(most: usize) -> Self {
        Self {
            most,
            done: 0,
            window: usize::MAX,
        }
    }

    /// `None` after the last one.
    async fn load(
        &mut self,
        work: &mut Work,
        needs: &[Need<'_>],
    ) -> Result<Option<Range<usize>>, ApiError> {
        let start = self.done;
        if start == needs.len() {
            return Ok(None);
        }
        if start > 0 {
            work.next_part().await?;
        }
        let end = start.saturating_add(self.window).min(needs.len());
        let count = work.load_first(&needs[start..end], self.most).await?;
        self.window = count.saturating_mul(2);
        self.done += count;
        Ok(Some(start..self.done))
    }
}

/// The batch was applied before. Changes nothing.
async fn again(
    mut work: Work,
    stored: &[u8],
    changes: &[PersonChange],
    part_bytes: usize,
    room: &mut Room,
) -> Result<Vec<PersonResult>, ApiError> {
    // It had room the first time, and what comes after it must not get that too.
    let mut stored = results::decode(stored, &mut work.room).map_err(ApiError::Internal)?;
    let known: Vec<_> = changes
        .iter()
        .map(|change| stored.get_mut(&change.event_uuid)?.pop_front())
        .collect();
    let missing = changes
        .iter()
        .zip(&known)
        .filter(|(_, known)| known.is_none());
    let missing: Vec<_> = missing.map(|(change, _)| change).collect();
    let needs: Vec<_> = missing.iter().map(|change| needs(change)).collect();
    let mut found = VecDeque::with_capacity(missing.len());
    let mut parts = Parts::new(part_bytes);
    while let Some(part) = parts.load(&mut work, &needs).await? {
        found.extend(missing[part].iter().map(|change| work.as_it_is(change)));
    }
    *room = work.room.clone();
    work.transaction.rollback().await?;
    let results = known
        .into_iter()
        .map(|known| known.or_else(|| found.pop_front()));
    let results: Option<Vec<_>> = results.collect();
    results.ok_or_else(|| ApiError::internal("wrong number of results"))
}

pub(crate) struct Group {
    created_at: DateTime<Utc>,
    pub(crate) properties: Properties,
    pub(crate) changed: bool,
}

impl Group {
    /// One that has to be written.
    pub(crate) fn new(created_at: DateTime<Utc>, properties: Properties) -> Self {
        Self {
            created_at,
            properties,
            changed: true,
        }
    }
}

impl Group {
    /// One after the other. One that would make the group too large is left out.
    fn set(&mut self, changes: impl Iterator<Item = Properties>) {
        let mut size = size_all(&self.properties);
        for set in changes {
            let news = set.into_iter();
            let news = news.filter(|(key, value)| self.properties.get(key) != Some(value));
            let news: Vec<_> = news.collect();
            let mut after = size;
            for (key, value) in &news {
                let old = self.properties.get(key);
                after += size_of(key, value);
                after -= old.map_or(0, |old| size_of(key, old));
            }
            if !news.is_empty() && after <= MAX_PROPERTIES_BYTES {
                self.properties.extend(news);
                (size, self.changed) = (after, true);
            }
        }
    }
}

pub(crate) type Groups = BTreeMap<(u8, String), Group>;

/// Bytes of the properties as text, of the groups that exist.
async fn group_sizes(
    work: &mut Work,
    groups: impl Iterator<Item = &(u8, String)>,
) -> Result<HashMap<(u8, String), usize>, ApiError> {
    let (types, keys): (Vec<_>, Vec<_>) = groups
        .map(|(index, key)| (i16::from(*index), key.as_str()))
        .unzip();
    if keys.len() == 1 {
        return Ok(HashMap::new());
    }
    work.steps.next(&mut work.transaction).await;
    let sizes = AssertSqlSafe(format!(
        "SELECT type_index, group_key, {TEXT_SIZE} FROM groups
         WHERE team_id = $1 AND (type_index, group_key) IN
             (SELECT * FROM unnest($2::smallint[], $3::text[]))"
    ));
    let sizes: Vec<(i16, String, i64)> = sqlx::query_as(sizes)
        .bind(work.team)
        .bind(types)
        .bind(keys)
        .fetch_all(&mut *work.transaction)
        .await?;
    let sizes = sizes.into_iter();
    let sizes = sizes.map(|(index, key, size)| ((index as u8, key), size as usize));
    Ok(sizes.collect())
}

pub(crate) async fn load_groups(
    work: &mut Work,
    groups: impl Iterator<Item = &(u8, String)>,
) -> Result<Groups, ApiError> {
    let (types, keys): (Vec<_>, Vec<_>) = groups
        .map(|(index, key)| (i16::from(*index), key.as_str()))
        .unzip();
    work.steps.next(&mut work.transaction).await;
    type Row = (i16, String, DateTime<Utc>, sqlx::types::Json<Properties>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT type_index, group_key, created_at, properties FROM groups
         WHERE team_id = $1 AND (type_index, group_key) IN
             (SELECT * FROM unnest($2::smallint[], $3::text[]))",
    )
    .bind(work.team)
    .bind(types)
    .bind(keys)
    .fetch_all(&mut *work.transaction)
    .await?;
    let rows = rows.into_iter();
    let rows = rows.map(|(index, key, created_at, properties)| {
        let group = Group {
            created_at,
            properties: properties.0,
            changed: false,
        };
        ((index as u8, key), group)
    });
    Ok(rows.collect())
}

pub(crate) async fn save_groups(work: &mut Work, groups: Groups) -> Result<(), ApiError> {
    let mut outbox = Outbox::default();
    let (mut types, mut keys, mut properties) = (vec![], vec![], vec![]);
    let mut created = vec![];
    for ((index, key), group) in groups.into_iter().filter(|(_, group)| group.changed) {
        let text = serde_json::to_string(&group.properties).map_err(ApiError::internal)?;
        let row = json!({
            "team_id": work.team, "type_index": index, "group_key": key, "properties": text,
            "created_at": clickhouse_time(group.created_at), "version": work.version, "is_deleted": 0,
        });
        outbox.add("group", row.to_string());
        types.push(i16::from(index));
        keys.push(key);
        properties.push(text);
        created.push(group.created_at);
    }
    if keys.is_empty() {
        return Ok(());
    }
    work.steps.next(&mut work.transaction).await;
    sqlx::query(
        "INSERT INTO groups (team_id, type_index, group_key, properties, version, created_at)
         SELECT $1, type_index, group_key, properties::jsonb, $5, created_at
         FROM unnest($2::smallint[], $3::text[], $4::text[], $6::timestamptz[])
             AS new (type_index, group_key, properties, created_at)
         ON CONFLICT (team_id, type_index, group_key)
         DO UPDATE SET properties = excluded.properties, version = excluded.version",
    )
    .bind(work.team)
    .bind(types)
    .bind(keys)
    .bind(properties)
    .bind(work.version)
    .bind(created)
    .execute(&mut *work.transaction)
    .await?;
    work.enqueue(outbox).await
}

async fn find_type(
    database: impl sqlx::PgExecutor<'_>,
    (project, group_type): &(ProjectId, String),
) -> Result<Option<u8>, ApiError> {
    let index: Option<i16> = sqlx::query_scalar(
        "SELECT type_index FROM group_types WHERE project_id = $1 AND group_type = $2",
    )
    .bind(project)
    .bind(group_type)
    .fetch_optional(database)
    .await?;
    Ok(index.map(|index| index as u8))
}

async fn add_type(pool: &PgPool, key: &(ProjectId, String)) -> Result<Option<u8>, ApiError> {
    let mut transaction = pool.begin().await?;
    // One at a time for the project. Also makes sure that it exists.
    let project = sqlx::query("SELECT FROM projects WHERE id = $1 FOR NO KEY UPDATE").bind(key.0);
    if project.execute(&mut *transaction).await?.rows_affected() == 0 {
        return Ok(None);
    }
    if let Some(known) = find_type(&mut *transaction, key).await? {
        return Ok(Some(known));
    }
    let index: Option<i16> = sqlx::query_scalar(
        "INSERT INTO group_types (project_id, type_index, group_type)
         SELECT $1, free::smallint, $2 FROM generate_series(0, 4) AS free
         WHERE NOT EXISTS (SELECT FROM group_types WHERE project_id = $1 AND type_index = free)
         ORDER BY free LIMIT 1
         RETURNING type_index",
    )
    .bind(key.0)
    .bind(&key.1)
    .fetch_optional(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(index.map(|index| index as u8))
}

#[cfg(test)]
impl PgPersons {
    /// Cuts the connection at this round trip of each call, counted from 1.
    pub(crate) fn cut_at(&self, step: usize) -> Self {
        let mut store = self.clone();
        store.steps = Steps {
            cut_at: Some(step),
            ..Steps::default()
        };
        store
    }

    pub(crate) fn steps_taken(&self) -> usize {
        self.steps.taken.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Has the properties of about this many bytes in memory at a time.
    pub(crate) fn with_parts_of(&self, part_bytes: usize) -> Self {
        Self {
            part_bytes,
            ..self.clone()
        }
    }

    pub(crate) fn counting(&self) -> (Self, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let mut store = self.clone();
        store.steps = Steps::default();
        let taken = store.steps.taken.clone();
        (store, taken)
    }
}
