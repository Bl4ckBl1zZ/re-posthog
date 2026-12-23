//! Runs queries for a team: loads what the compiler needs to know, limits how many
//! run at once, and keeps recent results.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::persons::PersonStore;
use app_core::query::{Freshness, QueryEngine, QueryRequest, QueryResponse};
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
use crate::execute::{Database, Limits, Rows, RunError, count_values, fetch, walk};
use crate::filters::{Filters, Rules, Scope, constant, properties};
use crate::hogql::ast;
use crate::hogql::schema::View;
use crate::hogql::{
    self, Action, Cohort, Compiled, Environment, Input, Inputs, Options, PropertyOwner,
    PropertyType, channel_rules, compile, parse_query,
};
use crate::insights::{Insight, laid_over};
use crate::queue::Queue;
use crate::web;
use crate::work::aside;

/// Queries that run at the same time. ClickHouse has 1.7 GB for them, its caches and
/// its merges.
const RUNNING: usize = 2;
/// Longer than one query may take, so that everyone gets a turn.
const QUEUE_TIME: Duration = Duration::from_secs(70);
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
}

/// How to run a query.
#[derive(Debug, Clone)]
pub struct Run {
    pub options: Options,
    pub limits: Limits,
    /// How old a kept result may be. Zero runs the query.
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
        RunError::Busy => ApiError::Unavailable(error.to_string()),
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
}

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
        }
    }

    pub async fn target(&self, team: TeamId) -> Result<Target, ApiError> {
        let team = self.teams.by_id(team).await?.ok_or(ApiError::NotFound)?;
        load_target(&self.postgres, &*self.persons, team).await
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
            let slot = self.queue.slot(team, QUEUE_TIME).await;
            let slot = slot.ok_or(RunError::Busy)?;
            let mut all = S::default();
            let add = |line: &[u8]| each(&mut all, line);
            walk(&self.database, &compiled, run.limits, slot, add).await?;
            serde_json::to_vec(&all)
                .map(Bytes::from)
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
        work: impl Future<Output = Result<Bytes, RunError>>,
    ) -> Result<(Arc<Kept>, bool), QueryError> {
        if let Some(old) = self.results.get(&key).await {
            let age = Utc::now().signed_duration_since(old.calculated_at);
            if age.to_std().unwrap_or_default() < max_age {
                return Ok((old, true));
            }
            self.results.invalidate(&key).await;
        }
        let work = async {
            let body = work.await?;
            Ok::<_, RunError>(Arc::new(Kept {
                values: count_values(&body),
                body,
                calculated_at: Utc::now(),
            }))
        };
        Ok((self.results.try_get_with(key, work).await?, false))
    }

    async fn answer(
        &self,
        target: &Target,
        compiled: Compiled,
        limits: Limits,
        max_age: Duration,
    ) -> Result<Answer, QueryError> {
        let team = target.environment.team;
        // Without the limit and the time zone the same rows, but another answer.
        let key = Sha256::digest(format!(
            "{:?}",
            (team, &compiled.sql, &compiled.params, limits.result_bytes)
        ));
        let work = async {
            let slot = self.queue.slot(team, QUEUE_TIME).await;
            let slot = slot.ok_or(RunError::Busy)?;
            fetch(&self.database, &compiled, limits, slot).await
        };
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
    let actions = sqlx::query_as::<_, (i64, String, Value, Option<DateTime<Utc>>)>(
        "SELECT id, name, steps, pinned_at FROM actions \
         WHERE project_id = $1 AND deleted_at IS NULL ORDER BY id",
    )
    .bind(team.project_id)
    .fetch_all(postgres);
    let groups = async { persons.group_types(team.project_id).await };
    let database =
        async { futures::try_join!(properties, cohorts, actions).map_err(ApiError::from) };
    let ((properties, cohorts, actions), group_types) = futures::try_join!(database, groups)?;

    let mut environment = Environment::new(team.id);
    // A wrong name cannot be saved, but it must not stop all queries either.
    environment.timezone = team.timezone.parse().unwrap_or(chrono_tz::Tz::UTC);
    environment.week_starts_monday = team.week_starts_monday;
    environment.person_properties_current = team.person_properties_current;
    environment.group_types = group_types;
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
}

pub(crate) fn read<T: for<'de> Deserialize<'de>>(attr: &str, value: &Value) -> Result<T, ApiError> {
    T::deserialize(value).map_err(|error| ApiError::invalid(attr, error.to_string()))
}

impl HogQlQuery {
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
            let value = match variable.is_null {
                Some(true) => &Value::Null,
                _ => &variable.value,
            };
            inputs.set(
                format!("variables.{}", variable.code_name),
                constant(value)?,
            );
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
            filters.previous = target.clock.previous(from, to, explicit, dates);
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
        inputs.apply(query)?;
        Ok(filters)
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
        let mut node: HogQlQuery = read("query", node)?;
        node.overlay(
            request.filters_override.as_ref(),
            request.variables_override.as_ref(),
        )?;
        let text = node.query.clone();
        let author = |error: QueryError| error.for_author(&text);
        let own = target.clone();
        let compiled = aside(move || {
            let mut query = parse_query(&node.query)?;
            let filters = node.prepare(&mut query, &own)?;
            let options = Options {
                filters: Some(filters),
                now: own.clock.now,
                ..Options::default()
            };
            Ok::<_, QueryError>(compile(&query, &own.environment, &options)?)
        });
        let compiled = compiled.await.map_err(author)?;
        let max_age = match request.freshness {
            Freshness::CacheAllowed => HOGQL_AGE,
            Freshness::Recalculate => Duration::ZERO,
        };
        let answer = self.answer(target, compiled, Limits::default(), max_age);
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
            let compiled = compile(&plan.query, &own.environment, &options)?;
            Ok::<_, QueryError>((plan, compiled))
        });
        let author = |error: QueryError| error.for_author("");
        let (plan, compiled) = made.await.map_err(author)?;
        // The end of the range is now, so it is never the same query again.
        let answer = self.answer(target, compiled, Limits::default(), Duration::ZERO);
        let answer = answer.await.map_err(author)?;
        let mut rows = answer.rows.rows;
        let limit = plan.limit as usize;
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
}

#[async_trait]
impl QueryEngine for Engine {
    async fn run(&self, team: TeamId, request: QueryRequest) -> Result<QueryResponse, ApiError> {
        let node = unwrap(&request.query);
        let Some(kind) = node.get("kind").and_then(Value::as_str) else {
            return Err(ApiError::invalid("query", "The query has no `kind`."));
        };
        let target = self.target(team).await?;
        let max_age = match request.freshness {
            Freshness::CacheAllowed => None,
            Freshness::Recalculate => Some(Duration::ZERO),
        };
        let insight = Insight::new(self, &target, max_age);
        match kind {
            "TrendsQuery" => insight.trends(&laid_over(node, &request)?).await,
            "CalendarHeatmapQuery" => insight.calendar(&laid_over(node, &request)?, true).await,
            "RetentionQuery" => insight.retention(&laid_over(node, &request)?).await,
            "PathsQuery" => insight.paths(&laid_over(node, &request)?).await,
            "LifecycleQuery" => insight.lifecycle(&laid_over(node, &request)?).await,
            "StickinessQuery" => insight.stickiness(&laid_over(node, &request)?).await,
            "ActorsQuery"
            | "InsightActorsQuery"
            | "StickinessActorsQuery"
            | "FunnelsActorsQuery" => insight.actors(node).await,
            "InsightActorsQueryOptions" => insight.actors_options(node).await,
            "FunnelsQuery" => insight.funnels(&laid_over(node, &request)?).await,
            "HogQLQuery" => self.hogql(&target, node, &request).await,
            "EventsQuery" => self.events(&target, node).await,
            kind if web::KINDS.contains(&kind) => {
                web::run(&insight, &laid_over(node, &request)?).await
            }
            _ => Err(ApiError::invalid(
                "query",
                format!("Queries of kind `{kind}` are not supported."),
            )),
        }
    }
}

/// For the endpoints that do not run anything.
pub(crate) async fn target(context: &Context, team: Arc<Team>) -> Result<Target, ApiError> {
    load_target(&context.postgres, &*context.persons, team).await
}
