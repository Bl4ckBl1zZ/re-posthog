//! Reads for evaluation: the definitions of a team, cached, and what is stored
//! about one person, in one statement.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::json::weight;
use app_core::persons::MAX_ID_CHARS;
use app_core::teams::Team;
use chrono::{DateTime, Utc};
use moka::future::Cache;
use moka::ops::compute::Op;
use moka::policy::EvictionPolicy;
use serde_json::Value;
use serde_json::value::RawValue;
use sqlx::types::Json;
use sqlx::{PgPool, Row};
use tokio::sync::watch;

use crate::evaluate::{Needs, Stored, Subject};
use crate::local::{self, LocalDefinitions};
use crate::matching;
use crate::model::{CohortRow, Definitions, FlagRow, Format};
use crate::properties::{self, Properties, unreadable};
use crate::request::COOKIELESS;
use crate::turns;

/// A change made elsewhere, such as to a cohort, is seen after this time. A
/// change to a flag is seen at once.
const FRESH: Duration = Duration::from_secs(2);
/// For a whole request of an SDK. They give up after about 3 seconds.
const REQUEST_TIME: Duration = Duration::from_secs(2);
/// While there are known flags, a request waits this long for newer ones.
const PATIENCE: Duration = Duration::from_millis(250);
/// A read of definitions continues for other requests when one gives up.
const LOAD_TIME: Duration = Duration::from_secs(20);
/// Known definitions that are older than this are reported.
const OLD: Duration = Duration::from_secs(10);
const REPORT_EVERY: Duration = Duration::from_secs(60);
/// The share of `cache_bytes` for flags: a quarter, for both caches together.
const CACHE_SHARE: u64 = 8;
/// For the flags and cohorts of a team as values. A thousand usual ones need a tenth of it.
const MOST_FILTERS: usize = 64 << 20;

/// When an answer must be there.
#[derive(Debug, Clone, Copy)]
pub struct Deadline(tokio::time::Instant);

impl Default for Deadline {
    fn default() -> Self {
        Self::after(REQUEST_TIME)
    }
}

impl Deadline {
    pub fn after(time: Duration) -> Self {
        Self(tokio::time::Instant::now() + time)
    }

    /// Runs a read, but not for longer than an SDK waits.
    pub async fn wait<T, E: Into<ApiError>>(
        self,
        read: impl Future<Output = Result<T, E>>,
    ) -> Result<T, ApiError> {
        match tokio::time::timeout_at(self.0, read).await {
            Ok(result) => result.map_err(Into::into),
            Err(_) => Err(ApiError::Unavailable("The database is too slow.".into())),
        }
    }
}

/// A cached value and the state of the tables it was made from.
struct Entry<T> {
    /// Changes when a row does.
    fingerprint: String,
    /// The start of the last read, or the end of one that failed.
    checked: Instant,
    /// The start of the last read that succeeded: what was stored then is known.
    confirmed: Instant,
    /// How many changes of the team this process had made when it was read.
    generation: u64,
    size: u32,
    value: Arc<T>,
}

impl<T> Entry<T> {
    /// The same value.
    fn again(&self) -> Self {
        Self {
            fingerprint: self.fingerprint.clone(),
            value: Arc::clone(&self.value),
            ..*self
        }
    }
}

enum Progress<T> {
    Reading,
    /// The database has answered, and the patterns are compiled.
    Building,
    Done(Arc<T>),
}

/// A read that is running. Its sender is gone without a value if it failed.
struct Flight<T> {
    generation: u64,
    started: tokio::time::Instant,
    result: watch::Receiver<Progress<T>>,
}

impl<T> Clone for Flight<T> {
    fn clone(&self) -> Self {
        Self {
            result: self.result.clone(),
            ..*self
        }
    }
}

struct Cached<T> {
    entries: OnceLock<Cache<i64, Arc<Entry<T>>>>,
    flights: Mutex<HashMap<i64, Flight<T>>>,
    /// Teams that got old definitions: when these were read, and last used.
    old: Mutex<HashMap<i64, (Instant, Instant)>>,
    reported: Mutex<Option<Instant>>,
}

impl<T> Default for Cached<T> {
    fn default() -> Self {
        Self {
            entries: OnceLock::new(),
            flights: Mutex::default(),
            old: Mutex::default(),
            reported: Mutex::default(),
        }
    }
}

/// The definitions of teams in memory.
#[derive(Default)]
pub struct Store {
    evaluated: Cached<Definitions>,
    local: Cached<LocalDefinitions>,
    /// Changes by this process, by team.
    generations: Mutex<HashMap<i64, u64>>,
}

/// How old the definitions are that are served because the database does not answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OldDefinitions {
    pub teams: usize,
    pub oldest: Duration,
}

impl OldDefinitions {
    /// In the text format of Prometheus.
    pub fn prometheus(self) -> String {
        let seconds = self.oldest.as_secs();
        format!(
            "# TYPE flags_old_definitions_teams gauge\nflags_old_definitions_teams {}\n\
             # TYPE flags_old_definitions_seconds gauge\nflags_old_definitions_seconds {seconds}\n",
            self.teams
        )
    }
}

/// The one store of this process, so that a write is seen by the next request.
pub fn store() -> &'static Store {
    static STORE: OnceLock<Store> = OnceLock::new();
    STORE.get_or_init(Store::default)
}

/// Makes the value from rows, and says about how much memory it takes. Runs where it may
/// take long, since patterns are compiled.
type Build<T> = fn(&Team, Rows) -> (T, usize);

/// Whether this needs a turn, see [`turns`]. Definitions for SDKs have no compiled patterns.
type IsLarge = fn(&Rows) -> bool;

impl Store {
    pub async fn definitions(
        &'static self,
        context: &Context,
        team: &Team,
        deadline: Deadline,
    ) -> Result<Arc<Definitions>, ApiError> {
        let build = |_: &Team, rows: Rows| {
            let size = rows.size;
            let definitions = Definitions::new(rows.flags, rows.cohorts, rows.group_types);
            let size = size.saturating_add(definitions.pattern_bytes);
            (definitions, size)
        };
        let generation = self.generation(team);
        let cached = &self.evaluated;
        let build = (Rows::have_large_patterns as IsLarge, build as Build<_>);
        cached.get(context, team, deadline, generation, build).await
    }

    pub async fn local(
        &'static self,
        context: &Context,
        team: &Team,
        deadline: Deadline,
    ) -> Result<Arc<LocalDefinitions>, ApiError> {
        let build = |team: &Team, rows: Rows| {
            let definitions = local::build(team, rows);
            let size = definitions.body.len();
            (definitions, size)
        };
        let generation = self.generation(team);
        let cached = &self.local;
        let build = ((|_| false) as IsLarge, build as Build<_>);
        cached.get(context, team, deadline, generation, build).await
    }

    /// For monitoring: zero while the database answers.
    pub fn old_definitions(&self) -> OldDefinitions {
        let (a, b) = (
            self.evaluated.old_definitions(),
            self.local.old_definitions(),
        );
        OldDefinitions {
            teams: a.teams.max(b.teams),
            oldest: a.oldest.max(b.oldest),
        }
    }

    fn generation(&self, team: &Team) -> u64 {
        let generations = lock(&self.generations);
        generations.get(&team.id.0).copied().unwrap_or_default()
    }

    /// The next request reads the flags of the team again. Call it after the commit.
    pub fn changed(&self, team: TeamId) {
        *lock(&self.generations).entry(team.0).or_default() += 1;
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T: Send + Sync + 'static> Cached<T> {
    fn entries(&self, context: &Context) -> &Cache<i64, Arc<Entry<T>>> {
        self.entries.get_or_init(|| {
            let capacity = context.config.cache_bytes / CACHE_SHARE;
            // What is larger than the cache would be read again for every request.
            let most = u32::try_from(capacity).unwrap_or(u32::MAX);
            Cache::builder()
                .max_capacity(capacity)
                .weigher(move |_, entry: &Arc<Entry<T>>| entry.size.min(most))
                // The default refuses a large entry while small ones are used more.
                .eviction_policy(EvictionPolicy::lru())
                .time_to_idle(Duration::from_secs(3600))
                .build()
        })
    }

    async fn get(
        &'static self,
        context: &Context,
        team: &Team,
        deadline: Deadline,
        generation: u64,
        build: (IsLarge, Build<T>),
    ) -> Result<Arc<T>, ApiError> {
        let known = self.entries(context).get(&team.id.0).await;
        // Not what is known to be outdated: a flag that was switched off must not stay on.
        // Without an answer, SDKs keep their last values, and ask again.
        let current = known.as_ref().filter(|it| it.generation >= generation);
        if let Some(entry) = current
            && entry.checked.elapsed() < FRESH
        {
            return Ok(Arc::clone(&entry.value));
        }
        let mut flight = self.join(context, team, generation, build);
        let until = match current {
            Some(_) => deadline.0.min(flight.started + PATIENCE),
            None => deadline.0,
        };
        let read = flight
            .result
            .wait_for(|it| !matches!(it, Progress::Reading));
        let mut old = None;
        if let Ok(Ok(progress)) = tokio::time::timeout_at(until, read).await {
            // Heavy patterns can take seconds. The change is not lost, only later.
            old = known
                .as_ref()
                .filter(|_| matches!(*progress, Progress::Building));
        }
        let until = match old {
            Some(_) => deadline.0.min(flight.started + PATIENCE),
            None => until,
        };
        let loaded = flight.result.wait_for(|it| matches!(it, Progress::Done(_)));
        if let Ok(Ok(progress)) = tokio::time::timeout_at(until, loaded).await
            && let Progress::Done(value) = &*progress
        {
            return Ok(Arc::clone(value));
        }
        let current = current.or(old);
        let Some(entry) = current else {
            return Err(ApiError::Unavailable("The flags cannot be read.".into()));
        };
        // Old flags are better than none.
        self.report(team.id, entry.confirmed);
        Ok(Arc::clone(&entry.value))
    }

    fn report(&self, team: TeamId, confirmed: Instant) {
        if confirmed.elapsed() < OLD {
            return;
        }
        lock(&self.old).insert(team.0, (confirmed, Instant::now()));
        let mut reported = lock(&self.reported);
        if reported.is_none_or(|reported| reported.elapsed() >= REPORT_EVERY) {
            *reported = Some(Instant::now());
            let OldDefinitions { teams, oldest } = self.old_definitions();
            let seconds = oldest.as_secs();
            tracing::warn!(teams, seconds, "flags are served from old definitions");
        }
    }

    fn old_definitions(&self) -> OldDefinitions {
        let mut old = lock(&self.old);
        old.retain(|_, (_, used)| used.elapsed() < 2 * REPORT_EVERY);
        let ages = old.values().map(|(confirmed, _)| confirmed.elapsed());
        OldDefinitions {
            teams: old.len(),
            oldest: ages.max().unwrap_or_default(),
        }
    }

    /// The running read of the team, or a new one. Not one from before a change.
    fn join(
        &'static self,
        context: &Context,
        team: &Team,
        generation: u64,
        build: (IsLarge, Build<T>),
    ) -> Flight<T> {
        let mut flights = lock(&self.flights);
        if let Some(flight) = flights.get(&team.id.0)
            && flight.generation >= generation
        {
            return flight.clone();
        }
        let (sender, result) = watch::channel(Progress::Reading);
        let flight = Flight {
            generation,
            started: tokio::time::Instant::now(),
            result,
        };
        flights.insert(team.id.0, flight.clone());
        let landing = Landing {
            flights: &self.flights,
            team: team.id.0,
            generation,
        };
        let (context, team) = (context.clone(), team.clone());
        tokio::spawn(async move {
            // Dropped before the sender, so that nobody joins a read that is over.
            let result = {
                let _landing = landing;
                self.reload(&context, &team, generation, build, &sender)
                    .await
            };
            match result {
                Ok(value) => drop(sender.send(Progress::Done(value))),
                Err(error) => tracing::warn!(team = %team.id, %error, "flags cannot be read"),
            }
        });
        flight
    }

    async fn reload(
        &self,
        context: &Context,
        team: &Team,
        generation: u64,
        build: (IsLarge, Build<T>),
        progress: &watch::Sender<Progress<T>>,
    ) -> Result<Arc<T>, ApiError> {
        let id = team.id.0;
        let started = Instant::now();
        let entries = self.entries(context);
        let known = entries.get(&id).await;
        let fingerprint = known.as_ref().map(|entry| entry.fingerprint.as_str());
        let read = Deadline::after(LOAD_TIME).wait(read(context, team, fingerprint));
        let entry = match (read.await, known) {
            (Ok((_, None)), Some(known)) => Entry {
                checked: started,
                confirmed: started,
                generation,
                ..known.again()
            },
            (Ok((fingerprint, rows)), _) => {
                progress.send_replace(Progress::Building);
                let (is_large, build) = build;
                let look = move || {
                    let rows = rows.unwrap_or_default();
                    (is_large(&rows), rows)
                };
                let looked = tokio::task::spawn_blocking(look).await;
                let (is_large, rows) = looked.map_err(ApiError::internal)?;
                // Old definitions are served meanwhile. The rows wait in memory: only they say
                // whether there are large patterns.
                let turn = turns::build(is_large).await?;
                let team = team.clone();
                let build = move || {
                    let _turn = turn;
                    build(&team, rows)
                };
                let built = tokio::task::spawn_blocking(build).await;
                let (value, size) = built.map_err(ApiError::internal)?;
                Entry {
                    fingerprint,
                    checked: started,
                    confirmed: started,
                    generation,
                    size: u32::try_from(size.saturating_add(1024)).unwrap_or(u32::MAX),
                    value: Arc::new(value),
                }
            }
            (Err(error), _) => {
                // Not every request asks a database that does not answer. What is known
                // is as old as before.
                let checked = Instant::now();
                let compute = entries.entry(id).and_compute_with(async |known| {
                    known.map_or(Op::Nop, |known| {
                        let known = known.into_value().again();
                        Op::Put(Arc::new(Entry { checked, ..known }))
                    })
                });
                compute.await;
                return Err(error);
            }
        };
        let value = Arc::clone(&entry.value);
        // A slow read must not replace what a later one found.
        let compute = entries.entry(id).and_compute_with(async |known| {
            let order = |entry: &Entry<T>| (entry.generation, entry.confirmed);
            match known.map(|known| known.into_value()) {
                Some(known) if order(&known) > order(&entry) => Op::Nop,
                _ => Op::Put(Arc::new(entry)),
            }
        });
        compute.await;
        lock(&self.old).remove(&id);
        Ok(value)
    }
}

/// Removes a flight when it is over, also after a panic.
struct Landing<T: 'static> {
    flights: &'static Mutex<HashMap<i64, Flight<T>>>,
    team: i64,
    generation: u64,
}

impl<T> Drop for Landing<T> {
    fn drop(&mut self) {
        let mut flights = lock(self.flights);
        let own = |flight: &Flight<T>| flight.generation == self.generation;
        if flights.get(&self.team).is_some_and(own) {
            flights.remove(&self.team);
        }
    }
}

/// Everything that definitions are made from.
#[derive(Default)]
pub struct Rows {
    pub flags: Vec<FlagRow>,
    pub cohorts: Vec<CohortRow>,
    pub group_types: Vec<(String, i32)>,
    /// About the memory that they take, for the cache.
    size: usize,
    /// While they are values.
    _turn: turns::Turn,
}

impl Rows {
    pub fn have_large_patterns(&self) -> bool {
        let flags = self.flags.iter().map(|flag| &flag.filters);
        turns::are_large(flags.chain(self.cohorts.iter().map(|cohort| &cohort.filters)))
    }
}

pub async fn load(context: &Context, team: &Team) -> Result<Rows, ApiError> {
    let (_, rows) = read(context, team, None).await?;
    Ok(rows.unwrap_or_default())
}

/// The state of the tables, and all rows if it is not the known one. One statement, so
/// that they belong together and cost one round trip. `xmin` is the transaction that
/// wrote a row last, so no writer has to keep a version up to date.
const READ: &str = "\
    WITH state AS MATERIALIZED (SELECT concat_ws('/', \
      (SELECT sum(hashtextextended(concat(id, ':', xmin), 0)) \
       FROM feature_flags WHERE team_id = $1), \
      (SELECT sum(hashtextextended(concat(id, ':', xmin), 0)) \
       FROM cohorts WHERE project_id = $2), \
      (SELECT sum(hashtextextended(concat(type_index, ':', xmin), 0)) \
       FROM group_types WHERE project_id = $2), \
      (SELECT sum(DISTINCT hashtextextended(feature_flag_id::text, 0)) \
       FROM experiments WHERE team_id = $1 AND deleted_at IS NULL), $3::text) AS fingerprint) \
    SELECT 0 AS kind, 0::bigint AS id, fingerprint AS key, '' AS name, false AS active, \
      false AS ensure_experience_continuity, 0 AS version, '' AS evaluation_runtime, \
      '' AS bucketing_identifier, '{}'::text[] AS evaluation_contexts, \
      false AS has_encrypted_payloads, false AS has_experiment, NULL::jsonb AS filters \
      FROM state \
    UNION ALL SELECT 1, id, key, name, active, ensure_experience_continuity, version, \
      evaluation_runtime, bucketing_identifier, evaluation_contexts, has_encrypted_payloads, \
      EXISTS (SELECT FROM experiments e WHERE e.feature_flag_id = feature_flags.id \
        AND e.deleted_at IS NULL), filters FROM feature_flags \
      WHERE team_id = $1 AND deleted_at IS NULL \
      AND (SELECT fingerprint FROM state) IS DISTINCT FROM $4 \
    UNION ALL SELECT 2, id, '', '', is_static, false, 0, '', '', '{}', false, false, filters \
      FROM cohorts WHERE project_id = $2 AND deleted_at IS NULL \
      AND (SELECT fingerprint FROM state) IS DISTINCT FROM $4 \
    UNION ALL SELECT 3, type_index, group_type, '', false, false, 0, '', '', '{}', false, false, NULL \
      FROM group_types WHERE project_id = $2 \
      AND (SELECT fingerprint FROM state) IS DISTINCT FROM $4 \
    ORDER BY kind, key";

async fn read(
    context: &Context,
    team: &Team,
    known: Option<&str>,
) -> Result<(String, Option<Rows>), ApiError> {
    let found = sqlx::query(READ)
        .bind(team.id)
        .bind(team.project_id)
        .bind(&team.timezone)
        .bind(known)
        .fetch_all(&context.postgres)
        .await?;
    let mut fingerprint = String::new();
    let mut rows = Rows::default();
    let mut weights = Vec::with_capacity(found.len());
    for row in &found {
        let text = row.try_get::<Option<Json<&RawValue>>, _>("filters")?;
        let text = text.map_or("", |Json(raw)| raw.get());
        weights.push(weight(text));
        rows.size += text.len();
    }
    let sum: usize = weights.iter().sum();
    rows._turn = turns::read(sum).await?;
    rows.size = rows.size.saturating_mul(4);
    if turns::is_much(sum) {
        rows.size = rows.size.max(sum.min(MOST_FILTERS));
    }
    if sum > MOST_FILTERS {
        tracing::warn!(team = %team.id, "the flags and cohorts of a team need too much memory");
    }
    let mut left = MOST_FILTERS;
    for (row, weight) in found.into_iter().zip(weights) {
        let kind: i32 = row.try_get("kind")?;
        // Null is something else than a document that serde cannot hold. One that would take
        // too much memory counts as such a document: its flag fails, and every answer says so.
        let document = |left: &mut usize| -> Result<(Value, Option<Format>), sqlx::Error> {
            let Some(Json(raw)) = row.try_get::<Option<Json<&RawValue>>, _>("filters")? else {
                return Ok((Value::Null, None));
            };
            let after = left.checked_sub(weight);
            if let Some(after) = after
                && let Ok(filters) = serde_json::from_str(raw.get())
            {
                *left = after;
                return Ok((filters, None));
            }
            Ok((Value::Null, Some(Format::of_text(raw.get()))))
        };
        let (filters, undecodable) = document(&mut left)?;
        match kind {
            0 => fingerprint = row.try_get("key")?,
            1 => rows.flags.push(FlagRow {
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
                has_experiment: row.try_get("has_experiment")?,
                filters,
                undecodable,
            }),
            2 => rows.cohorts.push(CohortRow {
                id: row.try_get("id")?,
                is_static: row.try_get("active")?,
                filters,
                undecodable: undecodable.is_some(),
            }),
            _ => {
                let index: i64 = row.try_get("id")?;
                rows.group_types.push((row.try_get("key")?, index as i32));
            }
        }
    }
    let is_known = known == Some(fingerprint.as_str());
    Ok((fingerprint, (!is_known).then_some(rows)))
}

/// Reads what the flags need. What fails is marked in the result, so that only
/// the flags that need it fail.
pub async fn read_stored(
    postgres: &PgPool,
    team: TeamId,
    definitions: &Definitions,
    subject: &Subject,
    needs: &Needs,
    deadline: Deadline,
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
    match deadline.wait(read.run()).await {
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
/// and `$6` groups, `$7` the id before login or null, `$8` flags with continuity, `$9`
/// what stands for visitors without cookies: stored, it is nobody's id. `$10` the
/// longest id: older versions stored longer ones, and requests are cut in the same way.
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
      SELECT o.person_id, o.flag_key, left(o.hash_key, $10) AS hash_key \
      FROM flag_hash_key_overrides o \
      WHERE o.team_id = $1 AND o.flag_key = ANY($8) AND o.hash_key <> $9 \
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
      ON CONFLICT (team_id, person_id, flag_key) DO UPDATE SET hash_key = excluded.hash_key \
        WHERE flag_hash_key_overrides.hash_key = $9 \
      RETURNING person_id, flag_key, hash_key \
    )";

const RESULT: &str = "\
    SELECT (SELECT properties::text FROM person) AS properties, \
      (SELECT created_at FROM person) AS created_at, \
      ARRAY(SELECT m.cohort_id FROM static_cohort_members m \
            JOIN person ON m.person_uuid = person.uuid \
            WHERE m.team_id = $1 AND m.cohort_id = ANY($4)) AS cohorts, \
      (SELECT jsonb_object_agg(g.type_index, g.properties)::text FROM groups g \
       WHERE $3 AND g.team_id = $1 AND (g.type_index, g.group_key) IN \
         (SELECT * FROM unnest($5::smallint[], $6::text[]))) AS groups, \
      (SELECT jsonb_agg(jsonb_build_array(owners.main, ids.flag_key, ids.hash_key)) \
       FROM ids JOIN owners USING (person_id)) AS ids, \
      (SELECT count(*) FROM owners) AS owners";

const MAX_CONFLICTS: usize = 3;

impl Read<'_> {
    async fn run(&self) -> Result<Stored, sqlx::Error> {
        let mut remember = self.needs.stored_ids && self.subject.anonymous_id.is_some();
        let mut conflicts = 0;
        loop {
            match self.once(remember).await {
                // A parallel request was first, or a merge moved the person. The next
                // statement sees what they did.
                Ok((_, false)) if remember => remember = false,
                Err(error) if remember && is_conflict(&error) && conflicts < MAX_CONFLICTS => {
                    conflicts += 1;
                }
                result => return Ok(result?.0),
            }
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
        let continuity =
            flags.filter(|flag| needs.stored_ids && flag.active && flag.has_continuity());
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
            .bind(COOKIELESS)
            .bind(MAX_ID_CHARS as i32)
            .fetch_one(self.postgres)
            .await?;

        let used = &self.definitions.used_keys;
        let person = match row.try_get::<Option<&str>, _>("properties")? {
            Some(text) => Properties::find(text, used).map_err(unreadable)?,
            None => Properties::default(),
        };
        let groups = match row.try_get::<Option<&str>, _>("groups")? {
            Some(text) => Properties::of_groups(text, used).map_err(unreadable)?,
            None => HashMap::new(),
        };
        let mut stored = Stored {
            static_cohorts: row.try_get::<Vec<i64>, _>("cohorts")?.into_iter().collect(),
            ..Stored::default()
        };
        match properties::place({ groups.values() }.chain([&person])) {
            Ok(place) => {
                stored.place = place;
                stored.person_properties = person.read().map_err(unreadable)?;
                let groups = groups.into_iter();
                let groups = groups.map(|(index, group)| Ok((index, group.read()?)));
                let groups: Result<_, serde_json::Error> = groups.collect();
                stored.group_properties = groups.map_err(unreadable)?;
            }
            Err(unread) => {
                tracing::warn!(team = %self.team, ?unread, "no memory for a person's properties");
                stored.unread = Some(unread);
                stored.properties_failed = true;
            }
        }
        if let Some(created_at) = row.try_get::<Option<DateTime<Utc>>, _>("created_at")? {
            let key = matching::person_created_at_key();
            stored
                .person_properties
                .insert(key, created_at.to_rfc3339().into());
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_definitions_are_reported() {
        let store = Store::default();
        let ago = |seconds| Instant::now().checked_sub(Duration::from_secs(seconds));
        store.evaluated.report(TeamId(1), ago(5).unwrap());
        assert_eq!(store.old_definitions(), OldDefinitions::default());
        assert!(lock(&store.evaluated.reported).is_none());

        store.evaluated.report(TeamId(1), ago(70).unwrap());
        store.evaluated.report(TeamId(2), ago(20).unwrap());
        let old = store.old_definitions();
        assert_eq!((old.teams, old.oldest.as_secs()), (2, 70));
        let text = old.prometheus();
        assert!(text.contains("\nflags_old_definitions_teams 2\n"), "{text}");
        assert!(
            text.ends_with("\nflags_old_definitions_seconds 70\n"),
            "{text}"
        );
        // Once a minute, and not for every request.
        let first = lock(&store.evaluated.reported).unwrap();
        store.evaluated.report(TeamId(2), ago(20).unwrap());
        assert_eq!(*lock(&store.evaluated.reported), Some(first));
        *lock(&store.evaluated.reported) = ago(61);
        store.evaluated.report(TeamId(2), ago(20).unwrap());
        assert!(lock(&store.evaluated.reported).unwrap() > first);
    }
}
