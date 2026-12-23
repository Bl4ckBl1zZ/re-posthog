//! [`PersonStore`] in Postgres.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId};
use app_core::persons::{
    GroupChange, ImportReport, ImportedPerson, MAX_PROPERTIES_BYTES, Person, PersonChange,
    PersonResult, PersonStore, Properties,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use moka::future::Cache;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::results;
use crate::text::{clean, clean_all, clean_time, is_illegal, is_long, size_all};
use crate::work::{Outbox, PATIENT, Steps, Work, clean_change, clean_import, clickhouse_time};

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
        let changes: Vec<_> = changes.into_iter().map(clean_change).collect();
        let mut work = self.begin(team).await?;
        work.steps.next(&mut work.transaction).await;
        let stored: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT results FROM person_batches WHERE team_id = $1 AND token = $2",
        )
        .bind(team)
        .bind(batch)
        .fetch_optional(&mut *work.transaction)
        .await?;
        if let Some(stored) = stored {
            return again(work, &stored, &changes).await;
        }

        let mut ids = HashSet::new();
        for change in &changes {
            let source = change.merge.as_ref().filter(|_| change.process);
            let source = source.map(|merge| &merge.source);
            let source = source.filter(|source| !is_illegal(source));
            let own = Some(&change.distinct_id).filter(|id| !is_long(id));
            ids.extend(own.into_iter().chain(source).cloned());
        }
        work.load(ids, vec![], vec![]).await?;
        let applied = changes.iter().map(|change| work.apply(change));
        let results: Vec<_> = applied.collect();
        work.save().await?;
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
            set: clean_all(change.set),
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
        let mut work = self.begin(team).await?;
        let mut groups = load_groups(&mut work, &changes).await?;
        for change in changes {
            let known = groups.entry((change.type_index, change.key));
            let group = known.or_insert_with(|| Group {
                created_at: change.timestamp.min(Utc::now()),
                properties: Properties::new(),
                changed: true,
            });
            let news = change.set.into_iter();
            let news = news.filter(|(key, value)| group.properties.get(key) != Some(value));
            let news: Vec<_> = news.collect();
            if news.is_empty() {
                continue;
            }
            let mut properties = group.properties.clone();
            properties.extend(news);
            if size_all(&properties) <= MAX_PROPERTIES_BYTES {
                (group.properties, group.changed) = (properties, true);
            }
        }
        save_groups(&mut work, groups).await?;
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

/// The batch was applied before. Changes nothing.
async fn again(
    mut work: Work,
    stored: &[u8],
    changes: &[PersonChange],
) -> Result<Vec<PersonResult>, ApiError> {
    let mut stored = results::decode(stored).map_err(ApiError::Internal)?;
    let known: Vec<_> = changes
        .iter()
        .map(|change| stored.get_mut(&change.event_uuid)?.pop_front())
        .collect();
    let missing = changes
        .iter()
        .zip(&known)
        .filter(|(_, known)| known.is_none());
    let missing = missing.map(|(change, _)| change.distinct_id.clone());
    let missing: HashSet<_> = missing.filter(|id| !is_long(id)).collect();
    if !missing.is_empty() {
        work.load(missing, vec![], vec![]).await?;
    }
    let results = known.into_iter().zip(changes);
    let results = results.map(|(known, change)| known.unwrap_or_else(|| work.as_it_is(change)));
    let results = results.collect();
    work.transaction.rollback().await?;
    Ok(results)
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

pub(crate) type Groups = BTreeMap<(u8, String), Group>;

pub(crate) async fn load_groups(
    work: &mut Work,
    changes: &[GroupChange],
) -> Result<Groups, ApiError> {
    let types = changes.iter().map(|change| i16::from(change.type_index));
    let keys = changes.iter().map(|change| change.key.as_str());
    work.steps.next(&mut work.transaction).await;
    type Row = (i16, String, DateTime<Utc>, sqlx::types::Json<Properties>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT type_index, group_key, created_at, properties FROM groups
         WHERE team_id = $1 AND (type_index, group_key) IN
             (SELECT * FROM unnest($2::smallint[], $3::text[]))",
    )
    .bind(work.team)
    .bind(types.collect::<Vec<_>>())
    .bind(keys.collect::<Vec<_>>())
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

    pub(crate) fn counting(&self) -> (Self, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let mut store = self.clone();
        store.steps = Steps::default();
        let taken = store.steps.taken.clone();
        (store, taken)
    }
}
