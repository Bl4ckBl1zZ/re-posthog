//! Runs queries for a team: loads what the compiler needs to know, limits how many
//! run at once, and keeps recent results.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::{TeamId, UserId};
use app_core::persons::PersonStore;
use app_core::query::{
    Freshness, PERSON_COLUMNS, People, QueryEngine, QueryRequest, QueryResponse, Waits,
};
use app_core::teams::{Team, TeamDirectory};
use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use moka::future::Cache;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::actions;
use crate::dates::{Clock, DateRange};
use crate::events_query::EventsQuery;
use crate::execute::{
    Database, Limits, Rows, RunError, StoredSessions, TOO_MUCH_MEMORY, count_values, fetch, walk,
};
use crate::filters::{Filters, Rules, Scope, constant, properties};
use crate::hogql::ast::{self, Expr, ExprKind};
use crate::hogql::build::{self, call, field, select};
use crate::hogql::schema::View;
use crate::hogql::{
    self, Action, Cohort, Compiled, Environment, Input, Inputs, Options, Param, ParamValue,
    PropertyOwner, PropertyType, channel_rules, compile, parse_query,
};
use crate::insights::{CompareInput, Insight, laid_over};
use crate::newest::{Found, Newest};
use crate::queue::{Need, Queue, Slot, Who};
use crate::sessions_query::{NewestPart, Plan as SessionsPlan, SessionsQuery, Stored};
use crate::traces;
use crate::usage::Usage;
use crate::web;
use crate::work::aside;

/// Queries that run at the same time. ClickHouse has 1.7 GB for them, its caches and
/// its merges.
const RUNNING: usize = 2;
/// For work that nobody looks at, which can be done again later.
const QUEUE_TIME: Duration = Duration::from_secs(300);
/// For people: on a slow server, some large dashboards at once take longer than five
/// minutes. Who closes the page leaves the queue. Also for long queries of anyone.
const LONG_QUEUE_TIME: Duration = Duration::from_secs(900);
/// How often a query without enough memory runs again, and how long it waits before.
const AGAIN: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_secs(1),
    Duration::from_secs(5),
];
/// Results that are read at the same time may need this much memory together, in KB.
const READING: u32 = 40_000;
/// Larger results are not kept.
const MAX_KEPT: usize = 4_000_000;
/// No result is kept longer.
const MAX_AGE: Duration = Duration::from_secs(3600);
/// How old a result of a HogQL query may be.
const HOGQL_AGE: Duration = Duration::from_secs(60);

/// Everything about a team that its queries depend on.
#[derive(Debug, Clone)]
pub struct Target {
    pub team: Arc<Team>,
    pub environment: Arc<Environment>,
    pub clock: Clock,
    /// Whose turn it is when queries wait.
    pub user: Option<UserId>,
}

/// How to run a query.
#[derive(Debug, Clone)]
pub struct Run {
    pub options: Options,
    pub limits: Limits,
    /// How old a kept result may be, or more if it took long, see [`lasts`]. Zero runs
    /// the query.
    pub max_age: Duration,
}

impl Run {
    /// For a query without a `LIMIT` of its own, `rows` is the limit, and
    /// [`Rows::has_more`] says if there are more. It is asked for here since an insight
    /// that silently leaves out rows is wrong.
    pub fn rows(rows: u64) -> Self {
        Self {
            options: Options {
                default_limit: rows,
                ..Options::default()
            },
            limits: Limits::default(),
            max_age: HOGQL_AGE,
        }
    }
}

impl Target {
    pub(crate) fn rules(&self) -> Rules<'_> {
        Rules::new(&self.environment, self.clock.now)
    }

    /// Property filters in PostHog's format as a condition on the table that the query
    /// calls `table`: its alias, or its name if it has none.
    pub fn filter(
        &self,
        table: &str,
        scope: Scope,
        filter: &Value,
    ) -> Result<ast::Expr, hogql::Error> {
        let mut condition = properties(filter, scope, &self.rules())?;
        let view = match scope {
            Scope::Event => View::Events,
            Scope::Person => View::Persons,
            Scope::Group => View::Groups(None),
            Scope::Session => View::Sessions,
        };
        hogql::qualify(&mut condition, view, table, &self.environment);
        Ok(condition)
    }

    /// The events of an action, from its `steps`, in the table that the query calls
    /// `table`.
    pub fn action(&self, table: &str, steps: &Value) -> Result<ast::Expr, hogql::Error> {
        let mut condition = actions::steps(steps, &self.rules())?;
        hogql::qualify(&mut condition, View::Events, table, &self.environment);
        Ok(condition)
    }

    /// The same for one that the project has.
    pub fn own_action(
        &self,
        table: &str,
        action: &hogql::Action,
    ) -> Result<ast::Expr, hogql::Error> {
        self.action(table, &actions::read(action))
    }

    /// The condition that leaves out the team's own people.
    pub fn without_test_accounts(
        &self,
        table: &str,
        scope: Scope,
    ) -> Result<ast::Expr, hogql::Error> {
        self.filter(table, scope, &self.team.test_account_filters)
    }
}

#[derive(Debug)]
pub struct Answer {
    pub rows: Rows,
    pub calculated_at: DateTime<Utc>,
    /// Whether it is an earlier result.
    pub is_cached: bool,
    /// Drop the answer soon: others may wait for its memory.
    _room: Option<OwnedSemaphorePermit>,
}

/// A result as ClickHouse wrote it, which needs far less memory than its values.
struct Kept {
    body: Bytes,
    values: usize,
    /// Without the time in the queue.
    took: Duration,
    calculated_at: DateTime<Utc>,
}

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    #[error(transparent)]
    HogQl(#[from] hogql::Error),
    /// The text can hold values from the data: see [`RunError`].
    #[error(transparent)]
    Run(#[from] Arc<RunError>),
}

impl QueryError {
    /// For the author of the HogQL in `text`.
    pub fn for_author(self, text: &str) -> ApiError {
        match self {
            Self::HogQl(error) => ApiError::Invalid {
                code: "invalid_hogql",
                detail: error.describe(text),
                attr: Some("query".into()),
            },
            Self::Run(error) => match &*error {
                RunError::Query(message) => ApiError::invalid("query", message.as_str()),
                other => general(other),
            },
        }
    }

    /// For people who did not write the HogQL, as in insights.
    pub fn for_reader(self) -> ApiError {
        match self {
            // Made from the settings of the insight, such as its filters.
            Self::HogQl(error) => ApiError::invalid("query", error.describe("")),
            Self::Run(error) => match &*error {
                RunError::Query(_) => ApiError::invalid(
                    "query",
                    "The query does not fit the data. Check its filters.",
                ),
                other => general(other),
            },
        }
    }
}

fn general(error: &RunError) -> ApiError {
    match error {
        RunError::Query(message) => ApiError::invalid("query", message.as_str()),
        RunError::Limit(message) => ApiError::Invalid {
            code: "query_limit",
            detail: (*message).to_owned(),
            attr: Some("query".to_owned()),
        },
        RunError::Busy | RunError::Crowded => ApiError::Unavailable(error.to_string()),
        // Only the code of a refusal, never its message.
        RunError::Other(error) => ApiError::internal(error.to_string()),
    }
}

/// The [`QueryEngine`] of the server.
pub struct Engine {
    pub(crate) postgres: sqlx::PgPool,
    database: Database,
    teams: Arc<dyn TeamDirectory>,
    persons: Arc<dyn PersonStore>,
    queue: Queue,
    reading: Arc<Semaphore>,
    results: Cache<[u8; 32], Arc<Kept>>,
    /// What can be read from the table `sessions`, and when that was asked.
    sessions: std::sync::Mutex<Option<(Instant, StoredSessions)>>,
    usage: Usage,
}

/// How long the answer to that is used. `QUERIES_ASK_AGAIN` in
/// `crates/persons/src/sessions.rs` is longer.
const SESSIONS_ASKED: Duration = Duration::from_secs(2);

impl Engine {
    /// `cache_bytes` is for all kept results together.
    pub fn new(
        postgres: sqlx::PgPool,
        database: Database,
        teams: Arc<dyn TeamDirectory>,
        persons: Arc<dyn PersonStore>,
        cache_bytes: u64,
    ) -> Self {
        let results = Cache::builder()
            .max_capacity(cache_bytes)
            .weigher(|_, kept: &Arc<Kept>| match kept.body.len() {
                size @ 0..MAX_KEPT => size as u32 + 200,
                _ => u32::MAX,
            })
            .time_to_live(MAX_AGE)
            .build();
        Self {
            postgres,
            database,
            teams,
            persons,
            queue: Queue::new(RUNNING),
            reading: Arc::new(Semaphore::new(READING as usize)),
            results,
            sessions: std::sync::Mutex::new(None),
            usage: Usage::default(),
        }
    }

    pub async fn target(&self, team: TeamId) -> Result<Target, ApiError> {
        let team = self.teams.by_id(team).await?.ok_or(ApiError::NotFound)?;
        let target = load_target(&self.postgres, &*self.persons, team).await?;
        Ok(self.with_sessions(target).await)
    }

    /// With what can be read from the table `sessions` now. Whoever makes sessions again waits
    /// only for queries that run, so this is asked again before each one of several.
    async fn with_sessions(&self, mut target: Target) -> Target {
        let stored = self.stored_sessions().await;
        let environment = Arc::make_mut(&mut target.environment);
        environment.has_sessions = stored.can_be_read;
        environment.has_session_counts = stored.have_counts;
        target
    }

    /// For tests: reads sessions only from the table, or only from the events.
    pub fn read_stored_sessions(&self, answer: bool) {
        let answer = StoredSessions {
            can_be_read: answer,
            have_counts: answer,
        };
        let mut known = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        *known = Some((Instant::now() + Duration::from_secs(86_400), answer));
    }

    /// If it cannot be asked, queries read the events, which are always right.
    async fn stored_sessions(&self) -> StoredSessions {
        let known = *self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((asked, answer)) = known
            && asked.elapsed() < SESSIONS_ASKED
        {
            return answer;
        }
        // A migration writes events again: see `crates/persons/src/sessions.rs`.
        let answer = match app_core::migration::is_open(&self.postgres).await {
            Ok(false) => self.database.stored_sessions().await,
            _ => StoredSessions::default(),
        };
        let mut known = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        *known = Some((Instant::now(), answer));
        answer
    }

    /// Runs a query, or gives a recent result of the same one. Equal queries that
    /// come at the same time run once. If the future is dropped, the query stops,
    /// unless someone else waits for it.
    pub async fn query(
        &self,
        target: &Target,
        query: &ast::Query,
        run: &Run,
    ) -> Result<Answer, QueryError> {
        let (query, options) = (query.clone(), run.options.clone());
        let environment = target.environment.clone();
        let compile = move || Ok::<_, QueryError>(compile(&query, &environment, &options)?);
        let compiled = aside(compile).await?;
        self.answer(target, compiled, run.limits, run.max_age).await
    }

    /// Like [`answer`](Self::answer), for a query that may want the newest events.
    async fn answer_newest(
        &self,
        target: &Target,
        compiled: Compiled,
        newest: Option<Newest>,
        max_age: Duration,
    ) -> Result<Answer, QueryError> {
        let limits = Limits::default();
        let Some(newest) = newest else {
            return self.answer(target, compiled, limits, max_age).await;
        };
        let work = async {
            match self.find_newest(target, newest, limits).await {
                Some(found) => found,
                // It tells what is wrong with the query, in the words of its author.
                None => self.once(target, &compiled, limits).await,
            }
        };
        self.answer_of(target, &compiled, limits, max_age, work)
            .await
    }

    /// Looks for the ids of the newest events, and then reads these. `None` if that is not
    /// possible.
    async fn find_newest(
        &self,
        target: &Target,
        newest: Newest,
        limits: Limits,
    ) -> Option<Result<(Bytes, Duration), RunError>> {
        let start = Instant::now();
        let (of_search, of_query) = newest.options();
        let environment = &target.environment;
        let compiled = |query: ast::Query, options: Options| {
            let own = environment.clone();
            aside(move || compile(&query, &own, &options))
        };
        let mut found = Vec::new();
        for search in newest.searches() {
            let search = compiled(search, of_search.clone()).await.ok()?;
            let body = match self.once(target, &search, limits).await {
                Ok((body, _)) => body,
                Err(error @ (RunError::Limit(_) | RunError::Busy | RunError::Crowded)) => {
                    return Some(Err(error));
                }
                Err(_) => return None,
            };
            let rows = Rows::read(&body, &search, chrono_tz::UTC).ok()?.rows;
            found = rows
                .iter()
                .map(|row| {
                    Some(Found {
                        id: row.first()?.as_str()?.parse().ok()?,
                        time: row.get(1)?.as_i64()?,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            if found.len() >= newest.rows() {
                break;
            }
        }
        let last = compiled(newest.of_found(&found), of_query).await.ok()?;
        let read = self.once(target, &last, limits).await;
        Some(read.map(|(body, _)| (body, start.elapsed())))
    }

    /// The time of the last event of these persons, from `recent` on or before it.
    ///
    /// Not in HogQL, which reads the column of every event to find the person after merges.
    /// Here the index of `person_id` finds the few that matter. An event that is stored
    /// twice has the same time, so there is no need for `FINAL` either.
    pub(crate) async fn last_seen(
        &self,
        target: &Target,
        persons: &[uuid::Uuid],
        recent: DateTime<Utc>,
        is_recent: bool,
    ) -> Result<Vec<(String, Value)>, QueryError> {
        let team = target.environment.team;
        let ids = Param {
            kind: "Array(UUID)",
            value: ParamValue::List(persons.iter().map(ToString::to_string).collect()),
        };
        let mine = format!(
            "SELECT DISTINCT distinct_id FROM person_overrides FINAL \
             WHERE team_id = {team} AND is_deleted = 0 AND person_id IN {{p0:Array(UUID)}}"
        );
        let mine = Compiled::of_sql(mine, vec![ids.clone()], &["distinct_id"]);
        let soon = Duration::from_secs(60);
        let mine = self.answer(target, mine, Limits::default(), soon).await?;
        let of_overrides = !mine.rows.rows.is_empty();
        let time = format!(
            "e.team_id = {team} AND e.timestamp {} {{p1:DateTime64(6, 'UTC')}}",
            if is_recent { ">=" } else { "<" }
        );
        let moved = |which: &str| {
            format!(
                "(SELECT distinct_id, person_id FROM person_overrides FINAL \
                 WHERE team_id = {team} AND is_deleted = 0{which})"
            )
        };
        let mut sql = format!(
            "SELECT toString(person) AS person, max(last) AS last FROM (\
             SELECT e.person_id AS person, max(e.timestamp) AS last FROM events AS e \
             WHERE {time} AND e.person_id IN {{p0:Array(UUID)}} \
             AND e.distinct_id NOT IN (SELECT distinct_id FROM {}) GROUP BY person",
            moved("")
        );
        if of_overrides {
            // Events from before a merge have the old person.
            let own = moved(" AND person_id IN {p0:Array(UUID)}");
            sql += &format!(
                " UNION ALL SELECT o.person_id AS person, max(e.timestamp) AS last \
                 FROM events AS e INNER JOIN {own} AS o ON o.distinct_id = e.distinct_id \
                 WHERE {time} AND e.distinct_id IN (SELECT distinct_id FROM {own}) GROUP BY person"
            );
        }
        sql += ") GROUP BY person";
        let recent = Param {
            kind: "DateTime64(6, 'UTC')",
            value: ParamValue::Text(recent.format("%Y-%m-%d %H:%M:%S%.6f").to_string()),
        };
        let query = Compiled::of_sql(sql, vec![ids, recent], &["person", "last"]);
        let found = self.answer(target, query, Limits::default(), soon).await?;
        let rows = found.rows.rows.into_iter();
        Ok(rows
            .filter_map(|row| match <[Value; 2]>::try_from(row) {
                Ok([Value::String(person), last]) => Some((person, last)),
                _ => None,
            })
            .collect())
    }

    /// The distinct ids of persons, at most `limit` for each. Those that were not made by
    /// an SDK come first.
    pub(crate) async fn distinct_ids(
        &self,
        target: &Target,
        persons: &[uuid::Uuid],
        limit: i64,
    ) -> Result<HashMap<String, Vec<String>>, ApiError> {
        let rows = sqlx::query_as::<_, (uuid::Uuid, String)>(
            "SELECT p.uuid, d.distinct_id FROM persons p CROSS JOIN LATERAL ( \
                 SELECT distinct_id FROM person_distinct_ids \
                 WHERE team_id = p.team_id AND person_id = p.id \
                 ORDER BY distinct_id ~ '^[0-9a-f]{8,}-[0-9a-f-]{20,}$', distinct_id LIMIT $3 \
             ) d WHERE p.team_id = $1 AND p.uuid = ANY($2)",
        )
        .bind(target.team.id)
        .bind(persons)
        .bind(limit)
        .fetch_all(&self.postgres)
        .await?;
        let mut all: HashMap<String, Vec<String>> = HashMap::new();
        for (person, id) in rows {
            all.entry(person.to_string()).or_default().push(id);
        }
        Ok(all)
    }

    /// Runs a query with many rows and folds them into one value, starting with
    /// `S::default()`. The value is kept like other results. `rules` says what `each`
    /// does besides the query. Also gives when it was calculated, and whether that was
    /// earlier.
    pub(crate) async fn fold<S>(
        &self,
        target: &Target,
        query: &ast::Query,
        run: &Run,
        rules: String,
        mut each: impl FnMut(&mut S, &[u8]) -> Result<(), RunError> + Send,
    ) -> Result<(S, DateTime<Utc>, bool), QueryError>
    where
        S: Default + Serialize + DeserializeOwned + Send,
    {
        let (query, options) = (query.clone(), run.options.clone());
        let environment = target.environment.clone();
        let compile = move || Ok::<_, QueryError>(compile(&query, &environment, &options)?);
        let compiled = aside(compile).await?;
        let team = target.environment.team;
        let key = Sha256::digest(format!(
            "{:?}",
            ("fold", team, &compiled.sql, &compiled.params, rules)
        ));
        let work = async {
            let mut tries = self.tries(target, &compiled, run.limits);
            let (all, took) = loop {
                let slot = tries.slot().await?;
                let mut all = S::default();
                let add = |line: &[u8]| each(&mut all, line);
                let start = Instant::now();
                match walk(&self.database, &compiled, tries.limits, slot, add).await {
                    Err(error) if tries.go_on(&error) => {}
                    done => {
                        done?;
                        break (all, start.elapsed());
                    }
                }
            };
            serde_json::to_vec(&all)
                .map(|body| (Bytes::from(body), took))
                .map_err(|error| RunError::Other(error.into()))
        };
        let (kept, is_cached) = self.kept(key.into(), run.max_age, work).await?;
        let all = serde_json::from_slice(&kept.body)
            .map_err(|error| Arc::new(RunError::Other(error.into())))?;
        Ok((all, kept.calculated_at, is_cached))
    }

    /// The result with this key, if it is not too old, or else that of `work`.
    async fn kept(
        &self,
        key: [u8; 32],
        max_age: Duration,
        work: impl Future<Output = Result<(Bytes, Duration), RunError>>,
    ) -> Result<(Arc<Kept>, bool), QueryError> {
        if let Some(old) = self.results.get(&key).await {
            let age = Utc::now().signed_duration_since(old.calculated_at);
            if age.to_std().unwrap_or_default() < lasts(max_age, old.took) {
                return Ok((old, true));
            }
            self.results.invalidate(&key).await;
        }
        let work = async {
            let (body, took) = work.await?;
            Ok::<_, RunError>(Arc::new(Kept {
                values: count_values(&body),
                body,
                took,
                calculated_at: Utc::now(),
            }))
        };
        Ok((self.results.try_get_with(key, work).await?, false))
    }

    fn tries(&self, target: &Target, compiled: &Compiled, limits: Limits) -> Tries<'_> {
        let params = compiled.params.0.iter().map(|param| match &param.value {
            ParamValue::Text(text) => text.len(),
            ParamValue::List(list) => list.iter().map(String::len).sum(),
        });
        Tries {
            queue: &self.queue,
            who: (target.environment.team, target.user),
            bytes: compiled.sql.len() + params.sum::<usize>(),
            is_long: compiled.reads_whole_json(),
            limits,
            done: 0,
        }
    }

    async fn answer(
        &self,
        target: &Target,
        compiled: Compiled,
        limits: Limits,
        max_age: Duration,
    ) -> Result<Answer, QueryError> {
        let work = self.once(target, &compiled, limits);
        self.answer_of(target, &compiled, limits, max_age, work)
            .await
    }

    /// Runs it, again if there was no memory. Also gives the time that it took.
    async fn once(
        &self,
        target: &Target,
        compiled: &Compiled,
        limits: Limits,
    ) -> Result<(Bytes, Duration), RunError> {
        let mut tries = self.tries(target, compiled, limits);
        loop {
            let slot = tries.slot().await?;
            let start = Instant::now();
            match fetch(&self.database, compiled, tries.limits, slot).await {
                Err(error) if tries.go_on(&error) => {}
                done => return done.map(|body| (body, start.elapsed())),
            }
        }
    }

    /// A recent result of the query, or else what `work` gives.
    async fn answer_of(
        &self,
        target: &Target,
        compiled: &Compiled,
        limits: Limits,
        max_age: Duration,
        work: impl Future<Output = Result<(Bytes, Duration), RunError>>,
    ) -> Result<Answer, QueryError> {
        let team = target.environment.team;
        // Without the limit and the time zone the same rows, but another answer.
        let key = Sha256::digest(format!(
            "{:?}",
            (team, &compiled.sql, &compiled.params, limits.result_bytes)
        ));
        let (kept, is_cached) = self.kept(key.into(), max_age, work).await?;
        // Measured: a value needs 32 bytes, and its text a place of its own.
        let kilobytes = (kept.values * 64 + kept.body.len()) / 1000 + 1;
        let kilobytes = u32::try_from(kilobytes).unwrap_or(READING).min(READING);
        let room = self
            .reading
            .clone()
            .acquire_many_owned(kilobytes)
            .await
            .ok();
        let timezone = target.environment.timezone;
        let calculated_at = kept.calculated_at;
        let compiled = compiled.clone();
        let read = move || {
            let rows = Rows::read(&kept.body, &compiled, timezone).map_err(Arc::new)?;
            Ok::<_, QueryError>(rows)
        };
        let rows = match kilobytes < 1000 {
            true => read()?,
            false => aside(read).await?,
        };
        Ok(Answer {
            rows,
            calculated_at,
            is_cached,
            _room: room,
        })
    }
}

/// How old a result may be. One that took long is kept for longer, a minute for each
/// second, or people with many large insights would wait for them again and again.
fn lasts(max_age: Duration, took: Duration) -> Duration {
    match max_age.is_zero() {
        true => max_age,
        false => max_age.max(took * 60).min(MAX_AGE),
    }
}

fn patience((_, user): Who, is_long: bool) -> Duration {
    match is_long || user.is_some() {
        true => LONG_QUEUE_TIME,
        false => QUEUE_TIME,
    }
}

/// The turns of one query. If there was no memory because of others, it gets another
/// one, in which it runs alone. If it needs too much itself, it runs once more with one
/// thread: each thread has groups of its own, so that needs less.
struct Tries<'a> {
    queue: &'a Queue,
    who: Who,
    bytes: usize,
    is_long: bool,
    limits: Limits,
    done: usize,
}

impl Tries<'_> {
    /// Whether it gets another turn after this error.
    fn go_on(&mut self, error: &RunError) -> bool {
        match error {
            RunError::Crowded => self.done <= AGAIN.len(),
            RunError::Limit(TOO_MUCH_MEMORY) if self.limits.threads > 1 => {
                self.limits.threads = 1;
                // Others may run next to it.
                self.done -= 1;
                true
            }
            _ => false,
        }
    }

    async fn slot(&mut self) -> Result<Slot, RunError> {
        let is_again = self.done > 0;
        let need = Need {
            alone: is_again,
            is_long: self.is_long,
        };
        let patience = patience(self.who, self.is_long);
        let slot = self.queue.slot(self.who, self.bytes, need, patience);
        let slot = slot.await.ok_or(RunError::Busy)?;
        if is_again {
            tracing::info!(team = %self.who.0, "a query runs again for lack of memory");
            tokio::time::sleep(AGAIN[self.done - 1]).await;
        }
        self.done += 1;
        Ok(slot)
    }
}

/// PostHog leaves out entries that it cannot read.
fn path_cleaning(filters: &Value) -> Vec<(String, String)> {
    let text = |filter: &Value, name| Some(filter.get(name)?.as_str()?.to_owned());
    let filters = filters.as_array().into_iter().flatten();
    let filters = filters.filter_map(|filter| {
        Some((
            text(filter, "regex")?,
            text(filter, "alias").unwrap_or_default(),
        ))
    });
    filters.collect()
}

/// Reads what the compiler must know about the team.
pub async fn load_target(
    postgres: &sqlx::PgPool,
    persons: &dyn PersonStore,
    team: Arc<Team>,
) -> Result<Target, ApiError> {
    let properties = sqlx::query_as::<_, (i16, Option<i16>, String, String)>(
        "SELECT type, group_type_index, name, property_type FROM property_definitions \
         WHERE project_id = $1 AND property_type IN ('Numeric', 'Boolean', 'DateTime')",
    )
    .bind(team.project_id)
    .fetch_all(postgres);
    let cohorts = sqlx::query_as::<_, (i64, String, i64)>(
        "SELECT c.id, c.name, coalesce(k.version, 0) FROM cohorts c \
         LEFT JOIN cohort_calculations k ON k.cohort_id = c.id AND k.team_id = $2 \
         WHERE c.project_id = $1 AND c.deleted_at IS NULL ORDER BY c.id",
    )
    .bind(team.project_id)
    .bind(team.id)
    .fetch_all(postgres);
    let actions = sqlx::query_as::<_, (i64, String, String, Option<DateTime<Utc>>)>(
        "SELECT id, name, steps::text, pinned_at FROM actions \
         WHERE project_id = $1 AND deleted_at IS NULL ORDER BY id",
    )
    .bind(team.project_id)
    .fetch_all(postgres);
    let issues = sqlx::query_as::<_, (String, String)>(
        "SELECT id::text, into_id::text FROM error_merged_issues WHERE team_id = $1 \
         ORDER BY id LIMIT 10000",
    )
    .bind(team.id)
    .fetch_all(postgres);
    let groups = async { persons.group_types(team.project_id).await };
    let database =
        async { futures::try_join!(properties, cohorts, actions, issues).map_err(ApiError::from) };
    let ((properties, cohorts, actions, issues), group_types) =
        futures::try_join!(database, groups)?;

    let mut environment = Environment::new(team.id);
    // A wrong name cannot be saved, but it must not stop all queries either.
    environment.timezone = team.timezone.parse().unwrap_or(chrono_tz::Tz::UTC);
    environment.week_starts_monday = team.week_starts_monday;
    environment.person_properties_current = team.person_properties_current;
    environment.person_names = team.person_names();
    environment.group_types = group_types;
    environment.merged_issues = issues;
    environment.path_cleaning = path_cleaning(&team.path_cleaning_filters);
    environment.channel_rules = channel_rules(&team.settings["modifiers"]);
    environment.property_types = properties
        .into_iter()
        .filter_map(|(owner, group, name, kind)| {
            let owner = match (owner, group.map(u8::try_from)) {
                (1, _) => PropertyOwner::Event,
                (2, _) => PropertyOwner::Person,
                (3, Some(Ok(index))) => PropertyOwner::Group(index),
                _ => return None,
            };
            let kind = match kind.as_str() {
                "Numeric" => PropertyType::Numeric,
                "Boolean" => PropertyType::Boolean,
                _ => PropertyType::DateTime,
            };
            Some(((owner, name), kind))
        })
        .collect();
    let cohorts = cohorts.into_iter();
    environment.cohorts = cohorts
        .map(|(id, name, version)| Cohort { id, name, version })
        .collect();
    environment.actions = actions
        .into_iter()
        .map(|(id, name, steps, pinned_at)| Action {
            id,
            name,
            steps,
            pinned_at,
        })
        .collect();
    let clock = Clock {
        now: Utc::now(),
        timezone: environment.timezone,
        week_starts_monday: team.week_starts_monday,
    };
    Ok(Target {
        user: None,
        team,
        environment: Arc::new(environment),
        clock,
    })
}

/// `HogQLQuery`, as saved in insights.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct HogQlQuery {
    pub query: String,
    filters: Option<HogQlFilters>,
    variables: Option<BTreeMap<String, Variable>>,
    /// For `{name}`.
    values: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct HogQlFilters {
    date_range: Option<DateRangeInput>,
    properties: Value,
    filter_test_accounts: Option<bool>,
    interval: Option<String>,
    breakdown_filter: Value,
    compare_filter: Option<CompareInput>,
}

impl HogQlFilters {
    /// The property to break down by, for `{filters.breakdown(...)}`.
    fn breakdown(&self) -> Result<Option<String>, &'static str> {
        let filter = &self.breakdown_filter;
        let (property, kind, bins) = match filter["breakdowns"].as_array().map(Vec::as_slice) {
            Some([one]) => (&one["property"], &one["type"], &one["histogram_bin_count"]),
            Some([_, _, ..]) => return Err("It works with one breakdown, not with several."),
            _ => (
                &filter["breakdown"],
                &filter["breakdown_type"],
                &filter["breakdown_histogram_bin_count"],
            ),
        };
        let property = match property {
            Value::Array(list) if list.len() > 1 => {
                return Err("It works with one breakdown, not with several.");
            }
            Value::Array(list) => list.first().unwrap_or(&Value::Null),
            one => one,
        };
        if property.is_null() {
            return Ok(None);
        }
        if kind == "cohort" {
            return Err("It cannot break down by cohorts.");
        }
        if !bins.is_null() {
            return Err("It cannot make groups of numbers.");
        }
        Ok(Some(match property {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        }))
    }

    /// What `{filters.breakdown(...)}` or `{filters.interval(...)}` stands for.
    fn call(&self, call: &ast::Call, span: hogql::Span) -> Result<Option<ExprKind>, hogql::Error> {
        let wrong = |message: String| hogql::Error::new(message, span);
        match call.name.as_str() {
            "{filters.interval}" => {
                let units = ["second", "minute", "hour", "day", "week", "month"];
                let usual = match call.args.as_slice() {
                    [] => "day",
                    [
                        ast::Expr {
                            kind: ExprKind::Constant(ast::Constant::String(unit)),
                            ..
                        },
                    ] if units.contains(&unit.as_str()) => unit,
                    _ => {
                        let message = "`{filters.interval(...)}` needs one interval.";
                        return Err(wrong(message.into()).suggest("Such as `'week'`."));
                    }
                };
                let unit = self.interval.as_deref().unwrap_or(usual);
                Ok(Some(ast::Expr::from(unit).kind))
            }
            "{filters.breakdown}" => {
                let key = self
                    .breakdown()
                    .map_err(|why| wrong(format!("`{{filters.breakdown(...)}}`: {why}")))?;
                // One group for all.
                let Some(key) = key else {
                    return Ok(Some(ExprKind::Constant(ast::Constant::Null)));
                };
                let (pairs, _) = call.args.as_chunks::<2>();
                let found = pairs.iter().find(|[name, _]| {
                    matches!(&name.kind, ExprKind::Constant(ast::Constant::String(name)) if *name == key)
                });
                let Some([_, value]) = found else {
                    let message =
                        format!("`{{filters.breakdown(...)}}` has no column for `{key}`.");
                    let instead = format!("Add `my_column AS '{key}'`, or `null AS '{key}'`.");
                    return Err(wrong(message).suggest(instead));
                };
                Ok(Some(value.kind.clone()))
            }
            _ => Ok(None),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct DateRangeInput {
    date_from: Option<String>,
    date_to: Option<String>,
    #[serde(rename = "explicitDate")]
    explicit_date: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct Variable {
    code_name: String,
    #[serde(default)]
    value: Value,
    #[serde(default, rename = "isNull")]
    is_null: Option<bool>,
    /// As the project has it. A query can also use a name that is not there any more.
    #[serde(skip)]
    known: Option<KnownVariable>,
}

#[derive(Debug, sqlx::FromRow)]
struct KnownVariable {
    code_name: String,
    #[sqlx(rename = "type")]
    kind: String,
    default_value: Option<Value>,
    is_multi: bool,
}

impl Variable {
    /// The value as PostHog reads it: `replace_variables` in `posthog/hogql/variables.py`.
    fn expr(&self, target: &Target) -> Result<Expr, hogql::Error> {
        let kind = self.known.as_ref().map(|known| known.kind.as_str());
        let is_multi = self.known.as_ref().is_some_and(|known| known.is_multi);
        let default = self.known.as_ref();
        let default = default.and_then(|known| known.default_value.as_ref());
        let value = match &self.value {
            _ if self.is_null == Some(true) => &Value::Null,
            Value::Null => default.unwrap_or(&Value::Null),
            value => value,
        };
        match (kind, value) {
            // Always a list, also with a value from before it could have several.
            (Some("List"), Value::Null) if is_multi => constant(&Value::Array(vec![])),
            (Some("List"), Value::Array(_)) if is_multi => constant(value),
            (Some("List"), one) if is_multi => Ok(build::array([constant(one)?])),
            (Some("List"), Value::Array(list)) => constant(list.first().unwrap_or(&Value::Null)),
            // `-7d` is a moment. Other texts are dates for ClickHouse to read.
            (Some("Date"), Value::String(text)) if is_relative(text) => {
                match target.clock.parse(text) {
                    Some((time, _)) => Ok(time.into()),
                    None => constant(value),
                }
            }
            _ => constant(value),
        }
    }
}

fn is_relative(text: &str) -> bool {
    let text = text.strip_prefix('-').unwrap_or(text);
    let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
    let mut letters = rest.chars();
    letters
        .next()
        .is_some_and(|unit| "hdwmqysHDWMQY".contains(unit))
        && ["", "Start", "End"].contains(&letters.as_str())
}

/// Filters of a dashboard.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct DashboardFilters {
    date_from: Option<String>,
    date_to: Option<String>,
    #[serde(rename = "explicitDate")]
    explicit_date: Option<bool>,
    properties: Value,
    interval: Option<String>,
    breakdown_filter: Value,
    #[serde(rename = "filterTestAccounts")]
    filter_test_accounts: Option<bool>,
}

pub(crate) fn read<T: for<'de> Deserialize<'de>>(attr: &str, value: &Value) -> Result<T, ApiError> {
    T::deserialize(value).map_err(|error| ApiError::invalid(attr, error.to_string()))
}

impl HogQlQuery {
    /// Finds the variables of the project that the query uses.
    pub(crate) async fn look_up(
        &mut self,
        postgres: &sqlx::PgPool,
        target: &Target,
    ) -> Result<(), ApiError> {
        let Some(variables) = self.variables.as_mut().filter(|all| !all.is_empty()) else {
            return Ok(());
        };
        let names: Vec<&str> = variables.values().map(|v| v.code_name.as_str()).collect();
        let known: Vec<KnownVariable> = sqlx::query_as(
            "SELECT code_name, type, default_value, is_multi FROM query_variables \
             WHERE project_id = $1 AND code_name = ANY($2)",
        )
        .bind(target.team.project_id)
        .bind(&names)
        .fetch_all(postgres)
        .await?;
        for one in known {
            let mut own = variables.values_mut();
            if let Some(variable) = own.find(|own| own.code_name == one.code_name) {
                variable.known = Some(one);
            }
        }
        Ok(())
    }

    /// Lays the filters and variables of a dashboard over those of the query.
    pub(crate) fn overlay(
        &mut self,
        filters: Option<&Value>,
        variables: Option<&Value>,
    ) -> Result<(), ApiError> {
        if let Some(over) = filters.filter(|value| !value.is_null()) {
            let over: DashboardFilters = read("filters_override", over)?;
            let own = self.filters.get_or_insert_default();
            if over.date_from.is_some() || over.date_to.is_some() {
                own.date_range = Some(DateRangeInput {
                    date_from: over.date_from,
                    date_to: over.date_to,
                    explicit_date: over.explicit_date,
                });
            }
            if !over.properties.is_null() {
                let both = vec![std::mem::take(&mut own.properties), over.properties];
                own.properties = Value::Array(both);
            }
            if over.interval.is_some() {
                own.interval = over.interval;
            }
            if !over.breakdown_filter.is_null() {
                own.breakdown_filter = over.breakdown_filter;
            }
            if over.filter_test_accounts.is_some() {
                own.filter_test_accounts = over.filter_test_accounts;
            }
        }
        if let Some(over) = variables.filter(|value| !value.is_null()) {
            let over: BTreeMap<String, Variable> = read("variables_override", over)?;
            let own = self.variables.get_or_insert_default();
            for (id, variable) in over {
                own.retain(|_, other| other.code_name != variable.code_name);
                own.insert(id, variable);
            }
        }
        Ok(())
    }

    /// Puts the values in place of the placeholders, except `{filters}`, which is
    /// for the compiler.
    pub(crate) fn prepare(
        &self,
        query: &mut ast::Query,
        target: &Target,
    ) -> Result<Filters, hogql::Error> {
        let mut inputs = Inputs::default();
        for (name, value) in self.values.iter().flatten() {
            inputs.set(name, constant(value)?);
        }
        for variable in self.variables.iter().flat_map(BTreeMap::values) {
            let name = format!("variables.{}", variable.code_name);
            inputs.set(name, variable.expr(target)?);
        }
        let none = HogQlFilters::default();
        let given = self.filters.as_ref().unwrap_or(&none);
        let mut filters = Filters {
            properties: given.properties.clone(),
            ..Filters::default()
        };
        if given.filter_test_accounts == Some(true) {
            filters.test_accounts = target.team.test_account_filters.clone();
        }
        if let Some(range) = &given.date_range {
            let (from, to) = (range.date_from.as_deref(), range.date_to.as_deref());
            let explicit = range.explicit_date == Some(true);
            filters.dates = target.clock.range(from, to, explicit).map_err(|text| {
                hogql::Error::new(format!("`{text}` is not a date."), hogql::Span::default())
            })?;
            let dates = &filters.dates;
            let compare = given.compare_filter.as_ref();
            let compare = compare.and_then(|compare| compare.compare_to.as_deref());
            filters.previous = match compare.filter(|text| !text.is_empty()) {
                None => target.clock.previous(from, to, explicit, dates),
                Some(_) if dates.from.is_none() => None,
                Some(text) => {
                    let friendly = &target.team.settings["human_friendly_comparison_periods"];
                    let friendly = friendly == &Value::Bool(true);
                    let previous = target.clock.compared_to(dates, text, friendly);
                    Some(previous.ok_or_else(|| {
                        let message = format!("`{text}` is not a time to compare with.");
                        hogql::Error::new(message, hogql::Span::default()).suggest("Such as `-1y`.")
                    })?)
                }
            };
        }
        let mut limits = |path: &str, range: &DateRange| {
            for (name, time) in [("from", range.from), ("to", range.to)] {
                let time = time.map_or(Input::NoLimit, |time| Input::Value(time.into()));
                inputs.0.insert(format!("{path}.dateRange.{name}"), time);
            }
        };
        limits("filters", &filters.dates);
        if let Some(previous) = &filters.previous {
            limits("filters.previous", previous);
        }
        let interval = given.interval.as_deref().unwrap_or("day");
        inputs.set("filters.interval", interval.into());
        query.visit_mut(&mut |expr| {
            if let ExprKind::Call(call) = &expr.kind
                && let Some(kind) = given.call(call, expr.span)?
            {
                expr.kind = kind;
            }
            Ok(())
        })?;
        inputs.apply(query)?;
        Ok(filters)
    }
}

/// Lays the filters of a dashboard over the insight inside a query for the people behind
/// it, so that they are those who were counted.
fn laid_under(node: &Value, request: &QueryRequest) -> Result<Value, ApiError> {
    let mut node = node.clone();
    let mut inner = &mut node;
    // The list, the data point, the insight, and nodes that only say how to show it.
    for _ in 0..8 {
        if inner["source"]["kind"].is_string() {
            inner = &mut inner["source"];
        } else {
            break;
        }
    }
    let kind = inner["kind"].as_str().unwrap_or_default();
    // A list of all people, or one from SQL, has no insight.
    if !kind.contains("Actors") && kind != "HogQLQuery" {
        *inner = laid_over(inner, request)?;
    }
    Ok(node)
}

fn not_supported(kind: &str) -> ApiError {
    let products = [
        ("MCP", "analytics of MCP servers"),
        ("Marketing", "marketing analytics"),
    ];
    match products.iter().find(|(start, _)| kind.starts_with(start)) {
        Some((_, product)) => ApiError::Invalid {
            code: "product_not_available",
            detail: format!("This server does not have {product}."),
            attr: Some("query".into()),
        },
        None => ApiError::invalid(
            "query",
            format!("Queries of kind `{kind}` are not supported."),
        ),
    }
}

/// The query inside the nodes that only say how to show it.
fn unwrap(mut query: &Value) -> &Value {
    for _ in 0..5 {
        match (
            query.get("kind").and_then(Value::as_str),
            query.get("source"),
        ) {
            (
                Some(
                    "DataVisualizationNode" | "DataTableNode" | "InsightVizNode" | "WebVitalsQuery",
                ),
                Some(source),
            ) => {
                query = source;
            }
            _ => break,
        }
    }
    query
}

impl Engine {
    async fn hogql(
        &self,
        target: &Target,
        node: &Value,
        request: &QueryRequest,
    ) -> Result<QueryResponse, ApiError> {
        self.hogql_with(target, node, request, false).await
    }

    /// `own_columns` as in [`Options`]: only for queries that the server writes.
    pub(crate) async fn hogql_with(
        &self,
        target: &Target,
        node: &Value,
        request: &QueryRequest,
        own_columns: bool,
    ) -> Result<QueryResponse, ApiError> {
        let mut node: HogQlQuery = read("query", node)?;
        node.overlay(
            request.filters_override.as_ref(),
            request.variables_override.as_ref(),
        )?;
        node.look_up(&self.postgres, target).await?;
        let text = node.query.clone();
        let author = |error: QueryError| error.for_author(&text);
        let own = target.clone();
        let compiled = aside(move || {
            let mut query = parse_query(&node.query)?;
            let filters = node.prepare(&mut query, &own)?;
            let options = Options {
                filters: Some(filters),
                now: own.clock.now,
                own_columns,
                ..Options::default()
            };
            let newest = Newest::of(&query, &options, own.clock.now, own.environment.timezone);
            Ok::<_, QueryError>((compile(&query, &own.environment, &options)?, newest))
        });
        let (compiled, newest) = compiled.await.map_err(author)?;
        let max_age = match request.freshness {
            Freshness::CacheAllowed => HOGQL_AGE,
            Freshness::Recalculate => Duration::ZERO,
        };
        let answer = self.answer_newest(target, compiled, newest, max_age);
        let answer = answer.await.map_err(author)?;
        let rows = answer.rows;
        Ok(QueryResponse {
            results: rows.rows.into_iter().map(Value::Array).collect(),
            columns: Some(rows.columns),
            types: Some(rows.types),
            has_more: rows.has_more,
            is_cached: answer.is_cached,
            calculated_at: answer.calculated_at,
            more: Default::default(),
        })
    }

    async fn events(&self, target: &Target, node: &Value) -> Result<QueryResponse, ApiError> {
        let node: EventsQuery = read("query", node)?;
        let own = target.clone();
        let made = aside(move || {
            let plan = node.plan(&own.team.test_account_filters, &own.rules())?;
            let options = Options {
                // The plan has its own, with one row more.
                max_limit: u64::from(plan.limit) + 1,
                ..Options::default()
            };
            let queries = plan.queries.iter();
            let compiled = queries.map(|query| compile(query, &own.environment, &options));
            let compiled = compiled.collect::<Result<Vec<_>, _>>()?;
            Ok::<_, QueryError>((plan, compiled))
        });
        let author = |error: QueryError| error.for_author("");
        let (plan, compiled) = made.await.map_err(author)?;
        let limit = plan.limit as usize;
        let mut last = None;
        for query in compiled {
            // The end of the range is now, so it is never the same query again.
            let answer = self.answer(target, query, Limits::default(), Duration::ZERO);
            let answer = last.insert(answer.await.map_err(author)?);
            if answer.rows.rows.len() > limit {
                break;
            }
        }
        let answer = last.ok_or_else(|| ApiError::internal("an events query without a query"))?;
        let mut rows = answer.rows.rows;
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        plan.shape(&mut rows, target.team.id.0);
        Ok(QueryResponse {
            results: rows.into_iter().map(Value::Array).collect(),
            columns: Some(plan.columns),
            types: Some(answer.rows.types),
            has_more,
            is_cached: false,
            calculated_at: answer.calculated_at,
            more: Default::default(),
        })
    }

    /// Where to look first for the sessions of a page that shows the newest ones. Empty if that
    /// brings nothing.
    async fn newest_sessions(
        &self,
        target: &Target,
        node: &SessionsQuery,
    ) -> Result<Vec<NewestPart>, QueryError> {
        let stored = Stored::of(&target.environment);
        let rules = target.rules();
        let Some((query, limit)) = node.candidates(&rules, stored)? else {
            return Ok(vec![]);
        };
        let environment = target.environment.clone();
        let options = Options {
            max_limit: u64::from(limit),
            ..Options::default()
        };
        let compiled = aside(move || Ok::<_, QueryError>(compile(&query, &environment, &options)?));
        let answer = self.answer(target, compiled.await?, Limits::default(), Duration::ZERO);
        Ok(node.newest(&answer.await?.rows.rows, &rules)?)
    }

    /// The sessions of a page, looked for in a part of the range or in all of it.
    async fn sessions_of(
        &self,
        target: &Target,
        node: &Arc<SessionsQuery>,
        newest: Option<NewestPart>,
    ) -> Result<(SessionsPlan, Answer), QueryError> {
        let (own, node) = (target.clone(), node.clone());
        let made = aside(move || {
            let stored = Stored::of(&own.environment);
            let test_accounts = &own.team.test_account_filters;
            let plan = node.plan(test_accounts, &own.rules(), stored, newest)?;
            let options = Options {
                // The plan has its own, with one row more.
                max_limit: u64::from(plan.skip) + u64::from(plan.limit) + 1,
                ..Options::default()
            };
            let compiled = compile(&plan.query, &own.environment, &options)?;
            Ok::<_, QueryError>((plan, compiled))
        });
        let (plan, compiled) = made.await?;
        let answer = self.answer(target, compiled, Limits::default(), Duration::ZERO);
        Ok((plan, answer.await?))
    }

    async fn sessions(&self, target: &Target, node: &Value) -> Result<QueryResponse, ApiError> {
        let node: Arc<SessionsQuery> = Arc::new(read("query", node)?);
        let author = |error: QueryError| error.for_author("");
        let mut target = target.clone();
        let mut found = None;
        let parts = self.newest_sessions(&target, &node).await.map_err(author)?;
        let has_parts = !parts.is_empty();
        for newest in parts {
            target = self.with_sessions(target).await;
            // Sessions made from all events are slow enough once.
            if !target.environment.has_sessions {
                break;
            }
            let (plan, mut answer) = self
                .sessions_of(&target, &node, Some(newest))
                .await
                .map_err(author)?;
            let rows = &mut answer.rows.rows;
            if rows.len() > plan.skip as usize + plan.limit as usize {
                rows.drain(..plan.skip as usize);
                found = Some((plan, answer));
                break;
            }
            if !node.is_worth_more(rows.len()) {
                break;
            }
        }
        let (plan, answer) = match found {
            Some(found) => found,
            None => {
                if has_parts {
                    target = self.with_sessions(target).await;
                }
                self.sessions_of(&target, &node, None)
                    .await
                    .map_err(author)?
            }
        };
        let (mut rows, mut types) = (answer.rows.rows, answer.rows.types);
        let has_more = rows.len() > plan.limit as usize;
        // If they are not sorted yet, nobody knows here which one is too many.
        if plan.sorted_by.is_none() {
            rows.truncate(plan.limit as usize);
        }
        let later = plan
            .query_later(&rows)
            .map_err(|error| author(error.into()))?;
        let (mut found, mut found_types) = (vec![], vec![]);
        if let Some(query) = later {
            let own = target.clone();
            let options = Options {
                max_limit: u64::from(plan.limit) + 1,
                ..Options::default()
            };
            let compiled = aside(move || {
                let compiled = compile(&query, &own.environment, &options)?;
                Ok::<_, QueryError>(compiled)
            });
            let compiled = compiled.await.map_err(author)?;
            let later = self.answer(&target, compiled, Limits::default(), Duration::ZERO);
            let later = later.await.map_err(author)?;
            (found, found_types) = (later.rows.rows, later.rows.types);
        }
        plan.fill(&mut rows, found);
        rows.truncate(plan.limit as usize);
        plan.fill_types(&mut types, &found_types);
        Ok(QueryResponse {
            results: rows.into_iter().map(Value::Array).collect(),
            columns: Some(plan.columns),
            types: Some(types),
            has_more,
            is_cached: false,
            calculated_at: answer.calculated_at,
            more: Default::default(),
        })
    }
}

#[async_trait]
impl QueryEngine for Engine {
    async fn run(&self, team: TeamId, request: QueryRequest) -> Result<QueryResponse, ApiError> {
        self.run_for(team, None, request).await
    }

    async fn run_for(
        &self,
        team: TeamId,
        user: Option<UserId>,
        request: QueryRequest,
    ) -> Result<QueryResponse, ApiError> {
        let node = unwrap(&request.query);
        let Some(kind) = node.get("kind").and_then(Value::as_str) else {
            return Err(ApiError::invalid("query", "The query has no `kind`."));
        };
        let mut target = self.target(team).await?;
        target.user = user;
        let max_age = match request.freshness {
            Freshness::CacheAllowed => None,
            Freshness::Recalculate => Some(Duration::ZERO),
        };
        let insight = Insight::new(self, &target, max_age);
        let answer = match kind {
            "TrendsQuery" => insight.trends(&laid_over(node, &request)?).await,
            "CalendarHeatmapQuery" => insight.calendar(&laid_over(node, &request)?, true).await,
            "RetentionQuery" => insight.retention(&laid_over(node, &request)?).await,
            "PathsQuery" => insight.paths(&laid_over(node, &request)?).await,
            "LifecycleQuery" => insight.lifecycle(&laid_over(node, &request)?).await,
            "StickinessQuery" => insight.stickiness(&laid_over(node, &request)?).await,
            "ActorsQuery"
            | "InsightActorsQuery"
            | "StickinessActorsQuery"
            | "FunnelsActorsQuery"
            | "FunnelCorrelationActorsQuery" => insight.actors(&laid_under(node, &request)?).await,
            "InsightActorsQueryOptions" => {
                let node = laid_under(node, &request)?;
                insight.actors_options(&node).await
            }
            "FunnelsQuery" => insight.funnels(&laid_over(node, &request)?).await,
            // Not in PostHog's formats: the texts to go on with in the SQL editor.
            "InsightSqlQuery" => {
                let source = laid_over(unwrap(&node["source"]), &request)?;
                Insight::as_sql(self, &target, &source).await
            }
            "FunnelCorrelationQuery" => insight.correlation(&laid_under(node, &request)?).await,
            "HogQLQuery" => self.hogql(&target, node, &request).await,
            "EventsQuery" => self.events(&target, node).await,
            "SessionsQuery" => self.sessions(&target, node).await,
            kind if traces::KINDS.contains(&kind) => {
                traces::run(self, &target, &laid_over(node, &request)?, &request).await
            }
            kind if web::KINDS.contains(&kind) => {
                web::run(&insight, &laid_over(node, &request)?).await
            }
            _ => Err(not_supported(kind)),
        }?;
        if !answer.is_cached {
            let actions = &target.environment.actions;
            self.usage.add(target.team.project_id, node, actions);
        }
        Ok(answer)
    }

    async fn save_usage(&self) {
        self.usage.save(&self.postgres).await;
    }

    fn waits(&self, team: TeamId, user: Option<UserId>, name: &str) -> Option<Waits> {
        self.queue.waits((team, user), name)
    }

    fn stop(&self) {
        self.queue.stop();
    }

    fn with_overrides(&self, request: &QueryRequest) -> Result<Value, ApiError> {
        let node = unwrap(&request.query);
        if node["kind"] != "ActorsQuery" {
            let detail = "Only the persons of an insight can be saved with filters of a dashboard.";
            return Err(ApiError::invalid("filters_override", detail));
        }
        // Variables are only for SQL, which has no list of persons. The list of an insight
        // does not use them either.
        laid_under(node, request)
    }

    async fn people(&self, team: TeamId, query: &Value) -> Result<People, ApiError> {
        let node = unwrap(query);
        let target = self.target(team).await?;
        match node["kind"].as_str() {
            Some("HogQLQuery") => self.hogql_people(&target, node).await,
            Some("ActorsQuery") => {
                let insight = Insight::new(self, &target, Some(Duration::ZERO));
                insight.people(node).await
            }
            _ => {
                let detail =
                    "Persons can come from an SQL query, or from the persons of an insight.";
                Err(ApiError::invalid("query", detail))
            }
        }
    }
}

/// More persons in one list need too much memory.
pub(crate) const MAX_PEOPLE: usize = 1_000_000;

impl Engine {
    async fn hogql_people(&self, target: &Target, node: &Value) -> Result<People, ApiError> {
        let mut node: HogQlQuery = read("query", node)?;
        node.look_up(&self.postgres, target).await?;
        let author = |error: QueryError| error.for_author(&node.query);
        let made = || {
            let mut query = parse_query(&node.query)?;
            let filters = node.prepare(&mut query, target)?;
            let options = Options {
                filters: Some(filters),
                now: target.clock.now,
                ..Options::default()
            };
            let columns = compile(&query, &target.environment, &options)?.columns;
            Ok::<_, QueryError>((query, options, columns))
        };
        let (query, options, columns) = made().map_err(author)?;
        let mut names = PERSON_COLUMNS.into_iter();
        let column = names.find(|name| columns.iter().any(|column| column == name));
        let column = column.ok_or_else(|| {
            let detail = "The query must have a column person_id or distinct_id.";
            ApiError::invalid("query", detail)
        })?;
        let ids = select([call("toString", [field(["found", column])]).named("id")]);
        let ids = ids.distinct().from_query(query, "found").build();
        Ok(People {
            ids: self.all_ids(target, &ids, options).await?,
            are_distinct_ids: column == "distinct_id",
        })
    }

    /// The first column of all rows.
    pub(crate) async fn all_ids(
        &self,
        target: &Target,
        query: &ast::Query,
        options: Options,
    ) -> Result<Vec<String>, ApiError> {
        let run = Run {
            options: Options {
                default_limit: MAX_PEOPLE as u64,
                max_limit: MAX_PEOPLE as u64,
                ..options
            },
            limits: Limits {
                // The rows are read one after the other.
                result_bytes: 1_000_000_000,
                ..Limits::default()
            },
            max_age: Duration::ZERO,
        };
        let add = |ids: &mut Vec<String>, line: &[u8]| {
            let (id,): (Option<String>,) =
                serde_json::from_slice(line).map_err(|error| RunError::Other(error.into()))?;
            ids.extend(id.filter(|id| !id.is_empty()));
            Ok(())
        };
        let folded = self.fold(target, query, &run, "ids".into(), add).await;
        let ids = folded.map_err(QueryError::for_reader)?.0;
        match ids.len() < MAX_PEOPLE {
            true => Ok(ids),
            false => Err(ApiError::invalid(
                "query",
                "The query has 1,000,000 persons or more.",
            )),
        }
    }
}

/// For code that writes queries, and for the endpoints that do not run anything.
pub async fn target(context: &Context, team: Arc<Team>) -> Result<Target, ApiError> {
    load_target(&context.postgres, &*context.persons, team).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A person who looks at the page gets an answer and no error, however slow it is.
    #[test]
    fn people_wait_as_long_as_long_queries() {
        let (team, user) = (TeamId(1), Some(app_core::ids::UserId(1)));
        assert_eq!(patience((team, user), false), LONG_QUEUE_TIME);
        assert_eq!(patience((team, None), true), LONG_QUEUE_TIME);
        assert_eq!(patience((team, None), false), QUEUE_TIME);
    }

    #[test]
    fn slow_results_last_longer() {
        let seconds = Duration::from_secs;
        for (max_age, took, expected) in [
            (180, 1, 180),
            (180, 10, 600),
            (900, 10, 900),
            (180, 100, 3600),
            // Calculate it again, whatever it takes.
            (0, 100, 0),
        ] {
            assert_eq!(lasts(seconds(max_age), seconds(took)), seconds(expected));
        }
    }
}
