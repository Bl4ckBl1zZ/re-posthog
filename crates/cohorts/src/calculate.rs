//! The jobs that find the members of cohorts and give them to queries.
//!
//! Queries read the members of one version in ClickHouse. A calculation writes a new
//! version and then switches to it, so members change all at once, and a query that has
//! begun keeps its version until the next calculation but one.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId};
use app_core::jobs::{JobError, JobHandler, NewJob};
use app_core::query::{Freshness, QueryRequest};
use app_query::engine::{QueryError, load_target};
use app_query::execute::{Database, Limits, execute};
use app_query::hogql::{Options, compile};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::import::{self, Column, Ids};
use crate::plan::{self, Known};

const CALCULATE: &str = "cohort_calculate";
const FILL: &str = "cohort_fill";
/// Members that are read and written at once. The query runs again for the next ones.
const PAGE: u32 = 250_000;
/// Results of a query that can become members.
pub const MAX_FILL: usize = 50_000;

#[derive(Debug, Deserialize)]
struct Payload {
    cohort: i64,
    team: i64,
}

fn job(kind: &'static str, cohort: i64, team: TeamId) -> NewJob {
    NewJob {
        unique_key: Some(format!("{cohort}:{team}")),
        max_attempts: 5,
        ..NewJob::new(kind, json!({"cohort": cohort, "team": team}))
    }
}

/// Calculates the cohort soon.
pub fn calculation(cohort: i64, team: TeamId) -> NewJob {
    job(CALCULATE, cohort, team)
}

/// Fills a static cohort with the results of its query soon.
pub fn filling(cohort: i64, team: TeamId) -> NewJob {
    job(FILL, cohort, team)
}

fn retry(error: ApiError) -> JobError {
    // Never the cause, which can have data in it.
    JobError::Retry(error.to_string())
}

#[derive(sqlx::FromRow)]
struct Cohort {
    is_static: bool,
    is_deleted: bool,
    query: Option<Value>,
}

async fn find(postgres: &PgPool, project: ProjectId, id: i64) -> Result<Option<Cohort>, ApiError> {
    let row = sqlx::query_as(
        "SELECT is_static, deleted_at IS NOT NULL AS is_deleted, query FROM cohorts
         WHERE project_id = $1 AND id = $2",
    );
    Ok(row.bind(project).bind(id).fetch_optional(postgres).await?)
}

pub struct Calculate;

#[async_trait]
impl JobHandler for Calculate {
    fn kind(&self) -> &'static str {
        CALCULATE
    }

    /// Two could take the memory that people need for their queries.
    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let Payload { cohort, team } =
            serde_json::from_value(payload).map_err(|_| JobError::Fatal("wrong payload".into()))?;
        calculate(context, TeamId(team), cohort).await
    }
}

/// What went wrong, for the people who made the cohort.
enum Failure {
    /// Until somebody changes the cohort.
    Criteria(String),
    Later(ApiError),
}

impl From<ApiError> for Failure {
    fn from(error: ApiError) -> Self {
        match error {
            ApiError::Invalid { detail, .. } => Self::Criteria(detail),
            other => Self::Later(other),
        }
    }
}

impl From<QueryError> for Failure {
    fn from(error: QueryError) -> Self {
        error.for_reader().into()
    }
}

impl From<app_core::clickhouse::Error> for Failure {
    fn from(error: app_core::clickhouse::Error) -> Self {
        Self::Later(ApiError::internal(error))
    }
}

impl From<sqlx::Error> for Failure {
    fn from(error: sqlx::Error) -> Self {
        Self::Later(error.into())
    }
}

pub async fn calculate(context: &Context, team: TeamId, cohort: i64) -> Result<(), JobError> {
    let Some(team) = context.teams.by_id(team).await.map_err(retry)? else {
        return Ok(());
    };
    let postgres = &context.postgres;
    let found = find(postgres, team.project_id, cohort)
        .await
        .map_err(retry)?;
    let Some(found) = found.filter(|cohort| !cohort.is_deleted) else {
        return forget(context, team.id, cohort, i64::MAX).await;
    };
    let started = Instant::now();
    let (version, visible): (i64, i64) = sqlx::query_as(
        "INSERT INTO cohort_calculations AS c (cohort_id, team_id, pending_version, started_at)
         VALUES ($1, $2, 1, now()) ON CONFLICT (cohort_id, team_id) DO UPDATE
         SET pending_version = greatest(c.version, c.pending_version) + 1, started_at = now()
         RETURNING pending_version, version",
    )
    .bind(cohort)
    .bind(team.id)
    .fetch_one(postgres)
    .await
    .map_err(|error| retry(error.into()))?;
    let team_id = team.id;
    let result = match found.is_static {
        true => copy(context, team_id, cohort, version).await,
        false => search(context, team, cohort, version).await,
    };
    match result {
        Ok(count) => {
            sqlx::query(
                "UPDATE cohort_calculations SET version = $3, member_count = $4,
                     calculated_at = now(), started_at = NULL, duration_ms = $5, errors = 0,
                     last_error = NULL, last_error_at = NULL
                 WHERE cohort_id = $1 AND team_id = $2 AND version < $3",
            )
            .bind(cohort)
            .bind(team_id)
            .bind(version)
            .bind(count)
            .bind(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX))
            .execute(postgres)
            .await
            .map_err(|error| retry(error.into()))?;
            forget(context, team_id, cohort, visible).await
        }
        Err(failure) => {
            let (text, error) = match failure {
                Failure::Criteria(text) => (text, None),
                Failure::Later(error) => (
                    "The database could not calculate it. It is tried again.".to_owned(),
                    Some(error),
                ),
            };
            sqlx::query(
                "UPDATE cohort_calculations SET errors = errors + 1, last_error = $3,
                     last_error_at = now(), started_at = NULL
                 WHERE cohort_id = $1 AND team_id = $2",
            )
            .bind(cohort)
            .bind(team_id)
            .bind(text)
            .execute(postgres)
            .await
            .map_err(|error| retry(error.into()))?;
            match error {
                Some(error) => {
                    if let ApiError::Internal(cause) = &error {
                        tracing::warn!(cohort, %cause, "cannot calculate a cohort");
                    }
                    Err(retry(error))
                }
                // It is shown at the cohort. Trying again needs a change.
                None => Ok(()),
            }
        }
    }
}

/// Finds the members of a dynamic cohort.
async fn search(
    context: &Context,
    team: std::sync::Arc<app_core::teams::Team>,
    cohort: i64,
    version: i64,
) -> Result<i64, Failure> {
    let known = Known::load(&context.postgres, team.project_id).await?;
    let target = load_target(&context.postgres, &*context.persons, team).await?;
    let limits = Limits {
        timeout: Duration::from_secs(290),
        read_rows: 20_000_000_000,
        result_bytes: 30_000_000,
        result_values: 3 * PAGE as usize,
        ..Limits::default()
    };
    let mut count = 0;
    let mut last = None;
    loop {
        let query = plan::members(&target, &known, cohort, last, PAGE).map_err(QueryError::from)?;
        let options = Options {
            max_limit: PAGE.into(),
            ..Options::default()
        };
        let compiled = compile(&query, &target.environment, &options).map_err(QueryError::from)?;
        let database = Database::of(context);
        let rows = execute(&database, &compiled, target.environment.timezone, limits).await;
        let rows = rows.map_err(|error| QueryError::from(std::sync::Arc::new(error)))?;
        let ids = rows
            .rows
            .iter()
            .filter_map(|row| row.first()?.as_str()?.parse().ok());
        let ids: Vec<Uuid> = ids.collect();
        if ids.len() != rows.rows.len() {
            let detail = "a member of a cohort is not a uuid";
            return Err(Failure::Later(ApiError::internal(detail)));
        }
        write(context, target.team.id, cohort, version, &ids).await?;
        count += ids.len() as i64;
        last = ids.last().copied();
        if ids.len() < PAGE as usize {
            return Ok(count);
        }
    }
}

/// Copies the members of a static cohort from Postgres, where merges move them.
async fn copy(context: &Context, team: TeamId, cohort: i64, version: i64) -> Result<i64, Failure> {
    let mut count = 0;
    let mut last = Uuid::nil();
    loop {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT person_uuid FROM static_cohort_members
             WHERE cohort_id = $1 AND team_id = $2 AND person_uuid > $3
             ORDER BY person_uuid LIMIT $4",
        )
        .bind(cohort)
        .bind(team)
        .bind(last)
        .bind(i64::from(PAGE))
        .fetch_all(&context.postgres)
        .await?;
        write(context, team, cohort, version, &ids).await?;
        count += ids.len() as i64;
        match ids.last() {
            Some(id) if ids.len() == PAGE as usize => last = *id,
            _ => return Ok(count),
        }
    }
}

async fn write(
    context: &Context,
    team: TeamId,
    cohort: i64,
    version: i64,
    ids: &[Uuid],
) -> Result<(), app_core::clickhouse::Error> {
    if ids.is_empty() {
        return Ok(());
    }
    let mut rows = String::with_capacity(ids.len() * 60);
    for id in ids {
        let _ = writeln!(rows, "{team}\t{cohort}\t{version}\t{id}");
    }
    let insert = "INSERT INTO cohort_members (team_id, cohort_id, version, person_id) \
                  FORMAT TabSeparated";
    let insert = context.clickhouse.statement(insert);
    insert.insert(rows.into(), None).await
}

/// Deletes the members of versions before `version`.
async fn forget(
    context: &Context,
    team: TeamId,
    cohort: i64,
    version: i64,
) -> Result<(), JobError> {
    if version <= 1 {
        return Ok(());
    }
    let delete = context.clickhouse.statement(
        "DELETE FROM cohort_members WHERE team_id = {team:Int64} AND cohort_id = {cohort:Int64} \
         AND version < {version:UInt64}",
    );
    let delete = delete
        .param("team", team)
        .param("cohort", cohort)
        .param("version", version)
        .setting("lightweight_deletes_sync", 0);
    match delete.execute().await {
        Ok(_) => Ok(()),
        // The next calculation deletes them too. Doing all again would only add more.
        Err(error) if version != i64::MAX => {
            tracing::warn!(cohort, %error, "cannot delete old members of a cohort");
            Ok(())
        }
        Err(error) => Err(JobError::Retry(error.to_string())),
    }
}

/// Runs the query of a static cohort and adds the persons in its results.
pub struct Fill;

#[async_trait]
impl JobHandler for Fill {
    fn kind(&self) -> &'static str {
        FILL
    }

    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let Payload { cohort, team } =
            serde_json::from_value(payload).map_err(|_| JobError::Fatal("wrong payload".into()))?;
        let (id, team) = (cohort, TeamId(team));
        let Some(team) = context.teams.by_id(team).await.map_err(retry)? else {
            return Ok(());
        };
        let postgres = &context.postgres;
        let cohort = find(postgres, team.project_id, id).await.map_err(retry)?;
        let query = cohort.filter(|cohort| cohort.is_static && !cohort.is_deleted);
        let Some(query) = query.and_then(|cohort| cohort.query) else {
            return Ok(());
        };
        let filled = async {
            let ids = persons_of(context, team.id, &query).await?;
            let added = import::add(postgres, team.id, id, ids).await?;
            import::remember(postgres, team.id, id, added).await
        };
        match filled.await {
            Ok(()) => context
                .jobs
                .enqueue(calculation(id, team.id))
                .await
                .map_err(retry),
            Err(ApiError::Invalid { detail, .. }) => {
                sqlx::query(
                    "INSERT INTO cohort_calculations AS c
                         (cohort_id, team_id, errors, last_error, last_error_at)
                     VALUES ($1, $2, 1, $3, now()) ON CONFLICT (cohort_id, team_id) DO UPDATE
                     SET errors = c.errors + 1, last_error = $3, last_error_at = now()",
                )
                .bind(id)
                .bind(team.id)
                .bind(detail)
                .execute(postgres)
                .await
                .map_err(|error| retry(error.into()))?;
                Ok(())
            }
            Err(error) => Err(retry(error)),
        }
    }
}

/// The query inside the nodes that only say how to show it.
fn source(mut query: &Value) -> &Value {
    for _ in 0..5 {
        match (query["kind"].as_str(), query.get("source")) {
            (Some("DataVisualizationNode" | "DataTableNode" | "InsightVizNode"), Some(source)) => {
                query = source;
            }
            _ => break,
        }
    }
    query
}

/// The columns that can say who somebody is, the best one first.
const COLUMNS: [(&str, Column); 6] = [
    ("person_id", Column::Person),
    ("actor_id", Column::Person),
    ("id", Column::Person),
    ("actor", Column::Person),
    ("person", Column::Person),
    ("distinct_id", Column::DistinctId),
];

async fn run(
    context: &Context,
    team: TeamId,
    query: Value,
) -> Result<(Vec<String>, Vec<Value>), ApiError> {
    let request = QueryRequest {
        query,
        filters_override: None,
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    let answer = context.query.run(team, request).await?;
    let rows = match answer.results {
        Value::Array(rows) => rows,
        _ => vec![],
    };
    Ok((answer.columns.unwrap_or_default(), rows))
}

fn best(columns: &[String]) -> Result<(usize, Column), ApiError> {
    let place = |name: &str| columns.iter().position(|column| column == name);
    let found = COLUMNS
        .iter()
        .find_map(|(name, kind)| Some((place(name)?, *kind)));
    found.ok_or_else(|| {
        let detail = "The query must have a column person_id or distinct_id.";
        ApiError::invalid("query", detail)
    })
}

/// The text of a SQL query around `query`. Its own limit counts.
fn around(query: &Value, columns: &str, limit: usize) -> Value {
    let mut outer = query.clone();
    let text = query["query"].as_str().unwrap_or_default();
    let text = text.trim().trim_end_matches(';');
    outer["query"] = format!("SELECT {columns} FROM (\n{text}\n) LIMIT {limit}").into();
    outer
}

/// Finds out before the cohort is made whether its query can work.
pub async fn check_query(context: &Context, team: TeamId, query: &Value) -> Result<(), ApiError> {
    let query = source(query);
    match query["kind"].as_str() {
        Some("HogQLQuery") => {
            let (columns, _) = run(context, team, around(query, "*", 0)).await?;
            best(&columns).map(drop)
        }
        Some("ActorsQuery") => Ok(()),
        _ => {
            let detail = "Persons can come from an SQL query, or from the persons of an insight.";
            Err(ApiError::invalid("query", detail))
        }
    }
}

async fn persons_of(context: &Context, team: TeamId, query: &Value) -> Result<Ids, ApiError> {
    let query = source(query);
    let (columns, rows) = match query["kind"].as_str() {
        Some("HogQLQuery") => {
            let (columns, _) = run(context, team, around(query, "*", 0)).await?;
            let (place, _) = best(&columns)?;
            let column = format!("DISTINCT {}", columns[place]);
            run(context, team, around(query, &column, MAX_FILL)).await?
        }
        _ => {
            let mut query = query.clone();
            query["limit"] = MAX_FILL.into();
            run(context, team, query).await?
        }
    };
    if rows.len() >= MAX_FILL {
        let detail = "The query has 50,000 results or more. Make several cohorts.";
        return Err(ApiError::invalid("query", detail));
    }
    let (place, column) = best(&columns)?;
    let ids = rows.iter().filter_map(|row| {
        let value = &row[place];
        let id = [value, &value["id"], &value["uuid"]];
        let mut id = id.into_iter().filter_map(Value::as_str);
        id.next().map(str::to_owned)
    });
    Ok(Ids {
        column,
        ids: ids.collect(),
    })
}

/// Calculates again what is old, since people come and go without any change to a cohort.
pub struct Schedule;

#[async_trait]
impl JobHandler for Schedule {
    fn kind(&self) -> &'static str {
        "cohort_schedule"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(600))
    }

    /// Each cohort once in an hour, or less often if that takes long, so that all of them
    /// together need only a small part of the database's time. Broken ones wait longer
    /// each time.
    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let error = |error: sqlx::Error| retry(error.into());
        // Members of static cohorts change when persons are merged or deleted.
        let due: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT c.id, t.id FROM cohorts c JOIN teams t ON t.project_id = c.project_id
             LEFT JOIN cohort_calculations k ON k.cohort_id = c.id AND k.team_id = t.id
             CROSS JOIN LATERAL (
                 SELECT greatest(k.calculated_at, k.last_error_at, k.started_at) AS last
             ) AS tried
             WHERE c.deleted_at IS NULL AND (NOT c.is_static OR k.version > 0)
                 AND (tried.last IS NULL OR tried.last < now() - greatest(
                     interval '1 hour',
                     coalesce(k.duration_ms, 0) * 50 * interval '1 millisecond',
                     CASE WHEN k.errors > 0
                         THEN interval '30 minutes' * (2 ^ least(k.errors, 8)) END))
             ORDER BY tried.last NULLS FIRST, c.id LIMIT 500",
        )
        .fetch_all(&context.postgres)
        .await
        .map_err(error)?;
        for (cohort, team) in due {
            let job = calculation(cohort, TeamId(team));
            context.jobs.enqueue(job).await.map_err(retry)?;
        }
        Ok(())
    }
}
