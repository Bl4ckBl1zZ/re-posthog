//! Reads for evaluation: the definitions of a team, cached, and what is stored
//! about one person, in one statement.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::teams::Team;
use chrono::{DateTime, Utc};
use moka::future::Cache;
use moka::ops::compute::Op;
use serde_json::{Map, Value};
use sqlx::types::Json;
use sqlx::{PgPool, Row};

use crate::evaluate::{Needs, Stored, Subject};
use crate::local::{self, LocalDefinitions};
use crate::matching;
use crate::model::{CohortRow, Definitions, FlagRow};

/// A change made elsewhere, such as to a cohort, is seen after this time. A
/// change to a flag is seen at once.
const FRESH: Duration = Duration::from_secs(2);
/// SDKs wait for the answer, so a slow database counts as one that is down.
const TIMEOUT: Duration = Duration::from_secs(3);
/// The share of `cache_bytes` for flags: a quarter, for both caches together.
const CACHE_SHARE: u64 = 8;

/// A cached value and the state of the tables it was made from.
struct Entry<T> {
    /// Changes when a row does.
    fingerprint: String,
    checked: Instant,
    size: u32,
    value: Arc<T>,
}

impl<T> Clone for Entry<T> {
    fn clone(&self) -> Self {
        Self {
            fingerprint: self.fingerprint.clone(),
            checked: self.checked,
            size: self.size,
            value: Arc::clone(&self.value),
        }
    }
}

type Entries<T> = Cache<i64, Arc<Entry<T>>>;

/// The definitions of teams in memory.
#[derive(Default)]
pub struct Store {
    evaluated: OnceLock<Entries<Definitions>>,
    local: OnceLock<Entries<LocalDefinitions>>,
}

fn new_cache<T: Send + Sync + 'static>(context: &Context) -> Entries<T> {
    Cache::builder()
        .max_capacity(context.config.cache_bytes / CACHE_SHARE)
        .weigher(|_, entry: &Arc<Entry<T>>| entry.size)
        .time_to_idle(Duration::from_secs(3600))
        .build()
}

/// The one store of this process, so that a write is seen by the next request.
pub fn store() -> &'static Store {
    static STORE: OnceLock<Store> = OnceLock::new();
    STORE.get_or_init(Store::default)
}

impl Store {
    pub async fn definitions(
        &self,
        context: &Context,
        team: &Team,
    ) -> Result<Arc<Definitions>, ApiError> {
        let cache = self.evaluated.get_or_init(|| new_cache(context));
        let build = |rows: Rows| {
            let size = rows.size.saturating_mul(4);
            (
                Definitions::new(rows.flags, rows.cohorts, rows.group_types),
                size,
            )
        };
        get(cache, context, team, build).await
    }

    pub async fn local(
        &self,
        context: &Context,
        team: &Team,
    ) -> Result<Arc<LocalDefinitions>, ApiError> {
        let cache = self.local.get_or_init(|| new_cache(context));
        let build = |rows: Rows| {
            let definitions = local::build(team, rows);
            let size = definitions.body.len();
            (definitions, size)
        };
        get(cache, context, team, build).await
    }

    /// Forgets a team after a change.
    pub async fn changed(&self, team: TeamId) {
        if let Some(cache) = self.evaluated.get() {
            cache.invalidate(&team.0).await;
        }
        if let Some(cache) = self.local.get() {
            cache.invalidate(&team.0).await;
        }
    }
}

async fn get<T: Send + Sync + 'static>(
    cache: &Entries<T>,
    context: &Context,
    team: &Team,
    build: impl FnOnce(Rows) -> (T, usize),
) -> Result<Arc<T>, ApiError> {
    let id = team.id.0;
    let known = cache.get(&id).await;
    if let Some(entry) = &known
        && entry.checked.elapsed() < FRESH
    {
        return Ok(Arc::clone(&entry.value));
    }
    // One request per team asks the database, the others wait for it.
    let reload = cache.entry(id).and_try_compute_with(async |entry| {
        let known = entry.map(|entry| entry.into_value());
        if let Some(known) = &known
            && known.checked.elapsed() < FRESH
        {
            return Ok(Op::Nop);
        }
        let entry = match (reload(context, team, known.as_deref(), build).await, known) {
            (Ok(entry), _) => entry,
            (Err(error), Some(known)) => {
                tracing::warn!(team = id, %error, "using the last known flags");
                Entry {
                    checked: Instant::now(),
                    ..Entry::clone(&known)
                }
            }
            (Err(error), None) => return Err(error),
        };
        Ok(Op::Put(Arc::new(entry)))
    });
    let result = tokio::time::timeout(2 * TIMEOUT, reload).await;
    let result = result.map_err(|_| ApiError::Unavailable("The database is too slow.".into()))?;
    let entry = result?.into_entry();
    let entry = entry.ok_or_else(|| ApiError::Unavailable("The flags are not loaded.".into()))?;
    Ok(Arc::clone(&entry.value().value))
}

async fn reload<T>(
    context: &Context,
    team: &Team,
    known: Option<&Entry<T>>,
    build: impl FnOnce(Rows) -> (T, usize),
) -> Result<Entry<T>, ApiError> {
    let fingerprint = fingerprint(context, team).await?;
    let checked = Instant::now();
    if let Some(known) = known.filter(|known| known.fingerprint == fingerprint) {
        return Ok(Entry {
            checked,
            ..Entry::clone(known)
        });
    }
    let (value, size) = build(load(context, team).await?);
    Ok(Entry {
        fingerprint,
        checked,
        size: u32::try_from(size + 1024).unwrap_or(u32::MAX),
        value: Arc::new(value),
    })
}

/// Runs a read, but not for longer than an SDK waits.
async fn in_time<T>(read: impl Future<Output = Result<T, sqlx::Error>>) -> Result<T, ApiError> {
    match tokio::time::timeout(TIMEOUT, read).await {
        Ok(result) => result.map_err(ApiError::from),
        Err(_) => Err(ApiError::Unavailable("The database is too slow.".into())),
    }
}

/// `xmin` is the transaction that wrote a row last, so no writer has to keep a
/// version up to date.
async fn fingerprint(context: &Context, team: &Team) -> Result<String, ApiError> {
    let query = sqlx::query_scalar(
        "SELECT concat_ws('/', \
         (SELECT sum(hashtextextended(concat(id, ':', xmin), 0)) \
          FROM feature_flags WHERE team_id = $1), \
         (SELECT sum(hashtextextended(concat(id, ':', xmin), 0)) \
          FROM cohorts WHERE project_id = $2), \
         (SELECT sum(hashtextextended(concat(type_index, ':', xmin), 0)) \
          FROM group_types WHERE project_id = $2), $3::text)",
    );
    let query = query
        .bind(team.id)
        .bind(team.project_id)
        .bind(&team.timezone);
    in_time(query.fetch_one(&context.postgres)).await
}

/// Everything that definitions are made from.
pub struct Rows {
    pub flags: Vec<FlagRow>,
    pub cohorts: Vec<CohortRow>,
    pub group_types: Vec<(String, i32)>,
    size: usize,
}

pub async fn load(context: &Context, team: &Team) -> Result<Rows, ApiError> {
    let flags = sqlx::query(
        "SELECT id, key, name, active, ensure_experience_continuity, version, evaluation_runtime, \
         bucketing_identifier, evaluation_contexts, has_encrypted_payloads, filters \
         FROM feature_flags WHERE team_id = $1 AND deleted_at IS NULL ORDER BY key",
    );
    let cohorts = sqlx::query(
        "SELECT id, is_static, filters FROM cohorts WHERE project_id = $1 AND deleted_at IS NULL",
    );
    let group_types =
        sqlx::query("SELECT group_type, type_index FROM group_types WHERE project_id = $1");
    let postgres = &context.postgres;
    in_time(async {
        let (flags, cohorts, group_types) = futures::try_join!(
            flags.bind(team.id).fetch_all(postgres),
            cohorts.bind(team.project_id).fetch_all(postgres),
            group_types.bind(team.project_id).fetch_all(postgres),
        )?;
        let mut size = 0;
        let mut document = |row: &sqlx::postgres::PgRow| {
            let raw: sqlx::postgres::PgValueRef<'_> = row.try_get_raw("filters")?;
            size += raw.as_bytes().map_or(0, <[u8]>::len);
            // A document that cannot be read is one that no flag server could use.
            Ok::<_, sqlx::Error>(match row.try_get::<Json<Value>, _>("filters") {
                Ok(Json(filters)) => filters,
                Err(_) => Value::Null,
            })
        };
        let mut rows = Rows {
            flags: Vec::with_capacity(flags.len()),
            cohorts: Vec::with_capacity(cohorts.len()),
            group_types: Vec::new(),
            size: 0,
        };
        for row in flags {
            rows.flags.push(FlagRow {
                id: row.try_get("id")?,
                key: row.try_get("key")?,
                name: row.try_get("name")?,
                active: row.try_get("active")?,
                ensure_experience_continuity: row.try_get("ensure_experience_continuity")?,
                version: row.try_get("version")?,
                evaluation_runtime: row.try_get("evaluation_runtime")?,
                bucketing_identifier: row.try_get("bucketing_identifier")?,
                evaluation_contexts: row.try_get("evaluation_contexts")?,
                has_encrypted_payloads: row.try_get("has_encrypted_payloads")?,
                filters: document(&row)?,
            });
        }
        for row in cohorts {
            rows.cohorts.push(CohortRow {
                id: row.try_get("id")?,
                is_static: row.try_get("is_static")?,
                filters: document(&row)?,
            });
        }
        for row in group_types {
            let index: i16 = row.try_get("type_index")?;
            rows.group_types
                .push((row.try_get("group_type")?, index.into()));
        }
        rows.size = size;
        Ok(rows)
    })
    .await
}

/// Reads what the flags need. What fails is marked in the result, so that only
/// the flags that need it fail.
pub async fn read_stored(
    postgres: &PgPool,
    team: TeamId,
    definitions: &Definitions,
    subject: &Subject,
    needs: &Needs,
) -> Stored {
    if !needs.properties && !needs.stored_ids {
        return Stored::default();
    }
    let read = Read {
        postgres,
        team,
        definitions,
        subject,
        needs,
    };
    match in_time(read.run()).await {
        Ok(stored) => stored,
        Err(error) => {
            tracing::warn!(%team, %error, "a person's data for flags cannot be read");
            Stored {
                properties_failed: needs.properties,
                ids_failed: needs.stored_ids,
                ..Stored::default()
            }
        }
    }
}

struct Read<'a> {
    postgres: &'a PgPool,
    team: TeamId,
    definitions: &'a Definitions,
    subject: &'a Subject,
    needs: &'a Needs,
}

/// `$1` team, `$2` distinct id, `$3` with properties, `$4` static cohorts, `$5`
/// and `$6` groups, `$7` the id before login or null, `$8` flags with continuity.
const PERSON: &str = "\
    WITH owners AS MATERIALIZED ( \
      SELECT d.person_id, bool_or(d.distinct_id = $2) AS main \
      FROM person_distinct_ids d \
      WHERE d.team_id = $1 AND d.distinct_id IN ($2, $7) GROUP BY d.person_id \
    ), person AS MATERIALIZED ( \
      SELECT p.id, p.uuid, p.properties, p.created_at \
      FROM persons p JOIN owners ON p.id = owners.person_id \
      WHERE p.team_id = $1 AND owners.main AND $3 \
    ), existing AS MATERIALIZED ( \
      SELECT o.person_id, o.flag_key, o.hash_key FROM flag_hash_key_overrides o \
      WHERE o.team_id = $1 AND o.flag_key = ANY($8) \
      AND o.person_id IN (SELECT person_id FROM owners) \
    )";

/// Keeps the id before login for every flag with continuity, if one lacks it.
const REMEMBER: &str = ", missing AS MATERIALIZED ( \
      SELECT EXISTS (SELECT FROM unnest($8) AS key \
                     WHERE key NOT IN (SELECT flag_key FROM existing)) AS any \
    ), added AS ( \
      INSERT INTO flag_hash_key_overrides (team_id, person_id, flag_key, hash_key) \
      SELECT $1, owners.person_id, key, $7 FROM owners CROSS JOIN unnest($8) AS key \
      WHERE (SELECT missing.any FROM missing) \
      ORDER BY owners.person_id, key \
      ON CONFLICT DO NOTHING RETURNING person_id, flag_key, hash_key \
    )";

const RESULT: &str = "\
    SELECT (SELECT properties FROM person) AS properties, \
      (SELECT created_at FROM person) AS created_at, \
      ARRAY(SELECT m.cohort_id FROM static_cohort_members m \
            JOIN person ON m.person_uuid = person.uuid \
            WHERE m.team_id = $1 AND m.cohort_id = ANY($4)) AS cohorts, \
      (SELECT jsonb_object_agg(g.type_index, g.properties) FROM groups g \
       WHERE $3 AND g.team_id = $1 AND (g.type_index, g.group_key) IN \
         (SELECT * FROM unnest($5::smallint[], $6::text[]))) AS groups, \
      (SELECT jsonb_agg(jsonb_build_array(owners.main, ids.flag_key, ids.hash_key)) \
       FROM ids JOIN owners USING (person_id)) AS ids, \
      (SELECT count(*) FROM owners) AS owners";

impl Read<'_> {
    async fn run(&self) -> Result<Stored, sqlx::Error> {
        let remember = self.needs.stored_ids && self.subject.anonymous_id.is_some();
        match self.once(remember).await {
            // A parallel request was first, or a merge moved the person. The
            // second statement sees what they did.
            Ok((_, false)) => Ok(self.once(false).await?.0),
            Err(error) if remember && is_conflict(&error) => Ok(self.once(true).await?.0),
            result => Ok(result?.0),
        }
    }

    /// The result, and whether it is complete.
    async fn once(&self, remember: bool) -> Result<(Stored, bool), sqlx::Error> {
        let statement = match remember {
            true => format!(
                "{PERSON}{REMEMBER}, ids AS (SELECT * FROM existing UNION ALL SELECT * FROM added), \
                 state AS (SELECT missing.any FROM missing) {RESULT}, \
                 (SELECT state.any FROM state) AS tried"
            ),
            false => format!("{PERSON}, ids AS (SELECT * FROM existing) {RESULT}, false AS tried"),
        };
        let (Subject { distinct_id, .. }, needs) = (self.subject, self.needs);
        let flags = self.definitions.flags.iter();
        let continuity = flags.filter(|flag| needs.stored_ids && flag.has_continuity());
        let continuity: Vec<&str> = continuity.map(|flag| flag.key.as_str()).collect();
        let (indexes, keys): (Vec<i16>, Vec<&str>) = needs
            .groups
            .iter()
            .map(|(index, key)| (*index as i16, key.as_str()))
            .unzip();
        let anonymous_id = self.subject.anonymous_id.as_deref();
        let row = sqlx::query(sqlx::AssertSqlSafe(statement))
            .bind(self.team)
            .bind(distinct_id)
            .bind(needs.properties)
            .bind(&self.definitions.static_cohorts)
            .bind(indexes)
            .bind(keys)
            .bind(anonymous_id.filter(|_| needs.stored_ids))
            .bind(&continuity)
            .fetch_one(self.postgres)
            .await?;

        let properties: Option<Json<Map<String, Value>>> = row.try_get("properties")?;
        let mut stored = Stored {
            person_properties: properties
                .map(|Json(properties)| properties)
                .unwrap_or_default(),
            static_cohorts: row.try_get::<Vec<i64>, _>("cohorts")?.into_iter().collect(),
            ..Stored::default()
        };
        if let Some(created_at) = row.try_get::<Option<DateTime<Utc>>, _>("created_at")? {
            let key = matching::person_created_at_key();
            stored
                .person_properties
                .insert(key, created_at.to_rfc3339().into());
        }
        let groups: Option<Json<HashMap<i32, Map<String, Value>>>> = row.try_get("groups")?;
        stored.group_properties = groups.map(|Json(groups)| groups).unwrap_or_default();
        // The person of the distinct id goes before the one of the earlier id.
        let ids: Option<Json<Vec<(bool, String, String)>>> = row.try_get("ids")?;
        let ids = ids.map(|Json(ids)| ids).unwrap_or_default();
        let found = ids.len();
        for (main, flag, id) in ids {
            if main || !stored.ids.contains_key(&flag) {
                stored.ids.insert(flag, id);
            }
        }
        let owners: i64 = row.try_get("owners")?;
        let expected = owners as usize * continuity.iter().collect::<HashSet<_>>().len();
        let complete = !row.try_get::<bool, _>("tried")? || found >= expected;
        Ok((stored, complete))
    }
}

/// The person was merged away meanwhile (23503), or two requests waited for
/// each other (40P01).
fn is_conflict(error: &sqlx::Error) -> bool {
    let error = error.as_database_error();
    let code = error.and_then(|error| error.code());
    matches!(code.as_deref(), Some("23503" | "40P01"))
}

/// PostHog's ETag of a body.
pub fn weak_etag(body: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(body);
    let hex: String = digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("W/\"{hex}\"")
}
