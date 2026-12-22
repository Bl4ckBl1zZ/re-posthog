//! Runs queries for a team: loads what the compiler needs to know, limits how many
//! run at once, and keeps recent results.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use app_core::clickhouse::ClickHouse;
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::persons::PersonStore;
use app_core::query::{Freshness, QueryEngine, QueryRequest, QueryResponse};
use app_core::teams::{Team, TeamDirectory};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use moka::future::Cache;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::dates::Clock;
use crate::events_query::EventsQuery;
use crate::execute::{Limits, Rows, RunError, execute};
use crate::filters::{Filters, constant};
use crate::hogql::ast;
use crate::hogql::{
    self, Cohort, Environment, Input, Inputs, Options, PropertyOwner, PropertyType, compile,
    parse_query,
};

/// Queries that run at the same time. Each may use 1 GB and 4 threads.
const RUNNING: usize = 6;
const RUNNING_PER_TEAM: usize = 4;
const QUEUE_TIME: Duration = Duration::from_secs(30);
/// No result is kept longer.
const MAX_AGE: Duration = Duration::from_secs(3600);
/// How old a result of a HogQL query may be.
const HOGQL_AGE: Duration = Duration::from_secs(60);

/// Everything about a team that its queries depend on.
#[derive(Debug, Clone)]
pub struct Target {
    pub team: Arc<Team>,
    pub environment: Environment,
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

impl Default for Run {
    fn default() -> Self {
        Self {
            options: Options::default(),
            limits: Limits::default(),
            max_age: HOGQL_AGE,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Answer {
    pub rows: Rows,
    pub calculated_at: DateTime<Utc>,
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
    postgres: sqlx::PgPool,
    clickhouse: ClickHouse,
    teams: Arc<dyn TeamDirectory>,
    persons: Arc<dyn PersonStore>,
    running: Arc<Semaphore>,
    by_team: Mutex<HashMap<TeamId, Weak<Semaphore>>>,
    results: Cache<[u8; 32], Arc<Answer>>,
}

impl Engine {
    /// `cache_bytes` is for all kept results together.
    pub fn new(
        postgres: sqlx::PgPool,
        clickhouse_read: ClickHouse,
        teams: Arc<dyn TeamDirectory>,
        persons: Arc<dyn PersonStore>,
        cache_bytes: u64,
    ) -> Self {
        let results = Cache::builder()
            .max_capacity(cache_bytes)
            .weigher(|_, answer: &Arc<Answer>| {
                u32::try_from(answer.rows.bytes + 200).unwrap_or(u32::MAX)
            })
            .time_to_live(MAX_AGE)
            .build();
        Self {
            postgres,
            clickhouse: clickhouse_read,
            teams,
            persons,
            running: Arc::new(Semaphore::new(RUNNING)),
            by_team: Mutex::default(),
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
    ) -> Result<(Arc<Answer>, bool), QueryError> {
        let compiled = compile(query, &target.environment, &run.options)?;
        let team = target.environment.team;
        let key = Sha256::digest(format!(
            "{:?}",
            (team, &compiled.sql, &compiled.params, &compiled.columns)
        ));
        let key: [u8; 32] = key.into();
        if let Some(answer) = self.results.get(&key).await {
            let age = Utc::now().signed_duration_since(answer.calculated_at);
            if age.to_std().unwrap_or_default() < run.max_age {
                return Ok((answer, true));
            }
            self.results.invalidate(&key).await;
        }
        let work = async {
            let _permits = self.wait(team).await?;
            let timezone = target.environment.timezone;
            let rows = execute(&self.clickhouse, &compiled, timezone, run.limits).await?;
            let calculated_at = Utc::now();
            Ok::<_, RunError>(Arc::new(Answer {
                rows,
                calculated_at,
            }))
        };
        let answer = self.results.try_get_with(key, work).await?;
        Ok((answer, false))
    }

    /// Waits until the query may run.
    async fn wait(
        &self,
        team: TeamId,
    ) -> Result<(OwnedSemaphorePermit, OwnedSemaphorePermit), RunError> {
        let own = {
            let mut teams = self.by_team.lock().unwrap_or_else(PoisonError::into_inner);
            teams.retain(|_, semaphore| semaphore.strong_count() > 0);
            let known = teams.get(&team).and_then(Weak::upgrade);
            known.unwrap_or_else(|| {
                let new = Arc::new(Semaphore::new(RUNNING_PER_TEAM));
                teams.insert(team, Arc::downgrade(&new));
                new
            })
        };
        let permits = async {
            let own = own.acquire_owned().await.ok()?;
            Some((own, self.running.clone().acquire_owned().await.ok()?))
        };
        let permits = tokio::time::timeout(QUEUE_TIME, permits).await;
        permits.ok().flatten().ok_or(RunError::Busy)
    }
}

/// Reads what the compiler must know about the team.
pub(crate) async fn load_target(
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
    let groups = async { persons.group_types(team.project_id).await };
    let database = async { futures::try_join!(properties, cohorts).map_err(ApiError::from) };
    let ((properties, cohorts), group_types) = futures::try_join!(database, groups)?;

    let mut environment = Environment::new(team.id);
    // A wrong name cannot be saved, but it must not stop all queries either.
    environment.timezone = team.timezone.parse().unwrap_or(chrono_tz::Tz::UTC);
    environment.week_starts_monday = team.week_starts_monday;
    environment.person_properties_current = team.person_properties_current;
    environment.group_types = group_types;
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
    let clock = Clock {
        now: Utc::now(),
        timezone: environment.timezone,
        week_starts_monday: team.week_starts_monday,
    };
    Ok(Target {
        team,
        environment,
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
        }
        for (name, time) in [("from", filters.dates.from), ("to", filters.dates.to)] {
            let time = time.map_or(Input::NoLimit, |time| Input::Value(time.into()));
            inputs.0.insert(format!("filters.dateRange.{name}"), time);
        }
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
            (Some("DataVisualizationNode" | "DataTableNode" | "InsightVizNode"), Some(source)) => {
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
        let run = async {
            let mut query = parse_query(&node.query)?;
            let filters = node.prepare(&mut query, target)?;
            let run = Run {
                options: Options {
                    filters: Some(filters),
                    now: target.clock.now,
                    ..Options::default()
                },
                max_age: match request.freshness {
                    Freshness::CacheAllowed => HOGQL_AGE,
                    Freshness::Recalculate => Duration::ZERO,
                },
                ..Run::default()
            };
            self.query(target, &query, &run).await
        };
        let (answer, is_cached) = run
            .await
            .map_err(|error: QueryError| error.for_author(&node.query))?;
        let rows = answer.rows.rows.iter().cloned().map(Value::Array);
        Ok(QueryResponse {
            results: rows.collect(),
            columns: Some(answer.rows.columns.clone()),
            types: Some(answer.rows.types.clone()),
            has_more: answer.rows.has_more,
            is_cached,
            calculated_at: answer.calculated_at,
        })
    }

    async fn events(&self, target: &Target, node: &Value) -> Result<QueryResponse, ApiError> {
        let node: EventsQuery = read("query", node)?;
        let run = async {
            let plan = node.plan(&target.team.test_account_filters, &target.clock)?;
            let run = Run {
                options: Options {
                    // The plan has its own, with one row more.
                    max_limit: u64::from(plan.limit) + 1,
                    ..Options::default()
                },
                // The end of the range is now, so it is never the same query again.
                max_age: Duration::ZERO,
                ..Run::default()
            };
            let (answer, _) = self.query(target, &plan.query, &run).await?;
            Ok::<_, QueryError>((plan, answer))
        };
        let (plan, answer) = run.await.map_err(|error| error.for_author(""))?;
        let mut rows = answer.rows.rows.clone();
        let limit = plan.limit as usize;
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        plan.shape(&mut rows, target.team.id.0);
        Ok(QueryResponse {
            results: rows.into_iter().map(Value::Array).collect(),
            columns: Some(plan.columns),
            types: Some(answer.rows.types.clone()),
            has_more,
            is_cached: false,
            calculated_at: answer.calculated_at,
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
        match kind {
            "HogQLQuery" => self.hogql(&target, node, &request).await,
            "EventsQuery" => self.events(&target, node).await,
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
