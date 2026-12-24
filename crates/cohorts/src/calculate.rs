//! The jobs that find the members of cohorts and give them to queries.
//!
//! Queries read the members of one version in ClickHouse. A calculation writes a new
//! version and then switches to it, so members change all at once, and a query that has
//! begun keeps its version until the next calculation but one.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId};
use app_core::jobs::{JobError, JobHandler, NewJob};
use app_core::json::Document;
use app_core::query::{Freshness, PERSON_COLUMNS, QueryRequest};
use app_core::teams::Team;
use app_query::engine::{QueryError, load_target};
use app_query::execute::{Database, Limits, RunError, each_row};
use app_query::hogql::{Options, compile};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::import::{self, Column, Ids};
use crate::plan::{self, Known};

const CALCULATE: &str = "cohort_calculate";
const FILL: &str = "cohort_fill";
/// Members that are written at once.
const PART: usize = 100_000;
/// More would need too much memory here.
const MAX_MEMBERS: usize = 5_000_000;
/// Of the time of the database, for all cohorts that are only calculated again because
/// time has passed: a quarter.
const BUDGET: Duration = Duration::from_secs(900);
/// How long a calculation pauses for the queries of people, and how long it may take when it
/// no longer does. Without an end, it would never be done while somebody always asks.
const POLITE: Duration = Duration::from_secs(30);
const FIRM: Duration = Duration::from_secs(295);
/// How often the oldest ones are looked for. They wait in short lines, so that a cohort
/// that somebody just changed has its turn soon.
const TICK: Duration = Duration::from_secs(60);

#[derive(Debug, Deserialize)]
struct Payload {
    cohort: i64,
    team: i64,
    /// Finds more persons for a cohort that exists already. Without it the stored query is used.
    #[serde(default)]
    query: Option<Value>,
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

/// Adds the results of another query to a static cohort soon. Two of them do not replace each
/// other, as they add different persons.
pub fn adding(cohort: i64, team: TeamId, query: &Value) -> NewJob {
    NewJob {
        max_attempts: 5,
        ..NewJob::new(
            FILL,
            json!({"cohort": cohort, "team": team, "query": query}),
        )
    }
}

/// Shows cohorts as being calculated from now on, since a job may have to wait.
pub async fn announce(
    db: &mut PgConnection,
    cohorts: &[i64],
    teams: &[TeamId],
) -> Result<(), ApiError> {
    let teams: Vec<i64> = teams.iter().map(|team| team.0).collect();
    sqlx::query(
        "INSERT INTO cohort_calculations (cohort_id, team_id, requested_at)
         SELECT cohort, team, clock_timestamp()
         FROM unnest($1::bigint[]) AS cohort CROSS JOIN unnest($2::bigint[]) AS team
         ORDER BY cohort, team
         ON CONFLICT (cohort_id, team_id) DO UPDATE SET requested_at = excluded.requested_at",
    )
    .bind(cohorts)
    .bind(teams)
    .execute(db)
    .await?;
    Ok(())
}

/// Calculates cohorts soon, because somebody changed something.
pub async fn request(
    context: &Context,
    db: &mut PgConnection,
    cohorts: &[i64],
    teams: &[TeamId],
) -> Result<(), ApiError> {
    announce(db, cohorts, teams).await?;
    for cohort in cohorts {
        for team in teams {
            let job = calculation(*cohort, *team);
            context.jobs.enqueue_in(db, job).await?;
        }
    }
    Ok(())
}

fn retry(error: ApiError) -> JobError {
    // Never the cause, which can have data in it.
    JobError::Retry(error.to_string())
}

#[derive(sqlx::FromRow)]
struct Cohort {
    is_static: bool,
    is_deleted: bool,
    name: String,
    /// Of a static one: criteria that were used once.
    #[sqlx(try_from = "Document")]
    filters: Value,
    #[sqlx(try_from = "Document")]
    query: Option<Value>,
}

async fn find(postgres: &PgPool, project: ProjectId, id: i64) -> Result<Option<Cohort>, ApiError> {
    let row = sqlx::query_as(
        "SELECT is_static, deleted_at IS NOT NULL AS is_deleted, name, filters,
             coalesce(query, 'null') AS query
         FROM cohorts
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
        let Payload { cohort, team, .. } =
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
    let (version, visible, found_fingerprint): (i64, i64, Option<i64>) = sqlx::query_as(
        "INSERT INTO cohort_calculations AS c (cohort_id, team_id, pending_version, started_at)
         VALUES ($1, $2, 1, now()) ON CONFLICT (cohort_id, team_id) DO UPDATE
         SET pending_version = greatest(c.version, c.pending_version) + 1, started_at = now()
         RETURNING pending_version, version, fingerprint",
    )
    .bind(cohort)
    .bind(team.id)
    .fetch_one(postgres)
    .await
    .map_err(|error| retry(error.into()))?;
    let (team_id, project) = (team.id, team.project_id);
    let result = match found.is_static {
        true => copy(context, team_id, cohort)
            .await
            .map(|members| (members, None)),
        false => match Known::load(postgres, project).await {
            Ok(known) => search(context, team, &known, cohort).await,
            Err(error) => Err(error.into()),
        },
    };
    let result = async {
        let (members, warning) = result?;
        let fingerprint = fingerprint(&members);
        let count = members.len() as i64;
        // Often nobody came or went. Then the ones that are there stay.
        let is_same = found_fingerprint == Some(fingerprint)
            && visible > 0
            && stored(context, team_id, cohort, visible).await? >= count;
        if !is_same {
            for part in members.chunks(PART) {
                write(context, team_id, cohort, version, part).await?;
            }
        }
        Ok::<_, Failure>((count, fingerprint, is_same, warning))
    };
    match result.await {
        Ok((count, fingerprint, is_same, warning)) => {
            sqlx::query(
                "UPDATE cohort_calculations SET version = $3, member_count = $4,
                     calculated_at = now(), started_at = NULL, duration_ms = $5, errors = 0,
                     last_error = NULL, last_error_at = NULL, fingerprint = $6, warning = $7,
                     requested_at = CASE WHEN requested_at > started_at THEN requested_at END
                 WHERE cohort_id = $1 AND team_id = $2 AND version <= $3",
            )
            .bind(cohort)
            .bind(team_id)
            .bind(if is_same { visible } else { version })
            .bind(count)
            .bind(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX))
            .bind(fingerprint)
            .bind(warning)
            .execute(postgres)
            .await
            .map_err(|error| retry(error.into()))?;
            keep(
                postgres,
                team_id,
                cohort,
                started.elapsed(),
                Some(count),
                None,
            )
            .await?;
            if is_same {
                return Ok(());
            }
            forget(context, team_id, cohort, visible).await?;
            match found.is_static {
                true => follow(context, team_id, project, cohort)
                    .await
                    .map_err(retry),
                false => Ok(()),
            }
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
                     last_error_at = now(), started_at = NULL, duration_ms = $4,
                     requested_at = CASE WHEN requested_at > started_at THEN requested_at END
                 WHERE cohort_id = $1 AND team_id = $2",
            )
            .bind(cohort)
            .bind(team_id)
            .bind(&text)
            .bind(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX))
            .execute(postgres)
            .await
            .map_err(|error| retry(error.into()))?;
            keep(
                postgres,
                team_id,
                cohort,
                started.elapsed(),
                None,
                Some(&text),
            )
            .await?;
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

/// Calculates the cohorts that use a static one, which read the members it has now. Dynamic
/// ones are put into the others with their criteria.
async fn follow(
    context: &Context,
    team: TeamId,
    project: ProjectId,
    cohort: i64,
) -> Result<(), ApiError> {
    let known = Known::load(&context.postgres, project).await?;
    let mut transaction = context.postgres.begin().await?;
    let cohorts = known.dependents(cohort);
    request(context, &mut transaction, &cohorts, &[team]).await?;
    Ok(transaction.commit().await?)
}

/// Of one cohort in one environment.
const HISTORY: i64 = 200;

/// Adds a calculation to the history, and removes the oldest ones.
async fn keep(
    postgres: &PgPool,
    team: TeamId,
    cohort: i64,
    duration: Duration,
    count: Option<i64>,
    error: Option<&str>,
) -> Result<(), JobError> {
    let done = sqlx::query(
        "WITH old AS (
             DELETE FROM cohort_history WHERE cohort_id = $1 AND team_id = $2 AND id <= (
                 SELECT id FROM cohort_history WHERE cohort_id = $1 AND team_id = $2
                 ORDER BY id DESC OFFSET $6 LIMIT 1)
         )
         INSERT INTO cohort_history (cohort_id, team_id, duration_ms, member_count, error)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(cohort)
    .bind(team)
    .bind(i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
    .bind(count)
    .bind(error)
    .bind(HISTORY - 1)
    .execute(postgres);
    done.await.map(drop).map_err(|error| retry(error.into()))
}

/// Changes when somebody comes or goes, whatever the order.
fn fingerprint(members: &[Uuid]) -> i64 {
    let mut all = 0_u64;
    for id in members {
        // A sum of the ids themselves would be the same for many groups.
        let (high, low) = id.as_u64_pair();
        let mut mixed = (high ^ low.rotate_left(32)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        mixed = (mixed ^ (mixed >> 29) ^ low).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        all = all.wrapping_add(mixed ^ (mixed >> 32));
    }
    all.cast_signed()
}

/// Finds the members of a dynamic cohort. People come first: the query uses one of the
/// two processors and a third of the memory, and pauses while others run, for a while.
async fn search(
    context: &Context,
    team: Arc<Team>,
    known: &Known,
    cohort: i64,
) -> Result<(Vec<Uuid>, Option<String>), Failure> {
    let target = load_target(&context.postgres, &*context.persons, team).await?;
    let limits = Limits {
        timeout: POLITE,
        memory_bytes: 500_000_000,
        spill_bytes: 200_000_000,
        read_rows: 20_000_000_000,
        result_bytes: 1_000_000_000,
        threads: 1,
        priority: 2,
        ..Limits::default()
    };
    let made = plan::members(&target, known, cohort);
    let (query, missing) = made.map_err(QueryError::from)?;
    let missing: Vec<String> = missing.iter().map(ToString::to_string).collect();
    let warning = (!missing.is_empty()).then(|| {
        let missing = missing.join(", ");
        format!("The criteria name what was deleted: {missing}. Nobody matches these.")
    });
    let options = Options {
        default_limit: MAX_MEMBERS as u64,
        max_limit: MAX_MEMBERS as u64,
        ..Options::default()
    };
    let compiled = compile(&query, &target.environment, &options).map_err(QueryError::from)?;
    let firm = Limits {
        timeout: FIRM,
        priority: 1,
        ..limits
    };
    let mut members = vec![];
    let mut done = Ok(());
    for limits in [limits, firm] {
        members.clear();
        let read = |line: &[u8]| {
            let (id,): (Uuid,) =
                serde_json::from_slice(line).map_err(|error| RunError::Other(error.into()))?;
            members.push(id);
            Ok(())
        };
        done = each_row(&Database::of(context), &compiled, limits, read).await;
        if !matches!(done, Err(RunError::Limit(_))) {
            break;
        }
    }
    done.map_err(|error| QueryError::from(Arc::new(error)))?;
    match members.len() < MAX_MEMBERS {
        true => Ok((members, warning)),
        false => Err(Failure::Criteria(
            "The cohort has 5,000,000 persons or more.".into(),
        )),
    }
}

/// The members of a static cohort. Postgres has them, since merges move them there.
async fn copy(context: &Context, team: TeamId, cohort: i64) -> Result<Vec<Uuid>, Failure> {
    let members = sqlx::query_scalar(
        "SELECT person_uuid FROM static_cohort_members WHERE cohort_id = $1 AND team_id = $2",
    );
    let members = members.bind(cohort).bind(team);
    Ok(members.fetch_all(&context.postgres).await?)
}

/// How many members are there. Fewer than expected after a cohort was deleted and brought
/// back, or with a backup from another time. One that is stored twice counts once.
async fn stored(
    context: &Context,
    team: TeamId,
    cohort: i64,
    version: i64,
) -> Result<i64, app_core::clickhouse::Error> {
    #[derive(Deserialize)]
    struct Count {
        count: String,
    }
    let count = context.clickhouse.statement(
        "SELECT toString(uniqExact(person_id)) AS count FROM cohort_members WHERE team_id = {team:Int64} \
         AND cohort_id = {cohort:Int64} AND version = {version:UInt64}",
    );
    let count = count
        .param("team", team)
        .param("cohort", cohort)
        .param("version", version);
    let rows: Vec<Count> = count.rows().await?;
    Ok(rows
        .first()
        .and_then(|row| row.count.parse().ok())
        .unwrap_or(0))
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
    // Waits, because deletes at the same time can get lost, and nobody would look for the
    // members of a cohort that is gone.
    let condition = "team_id = {team:Int64} AND cohort_id = {cohort:Int64} \
                     AND version < {version:UInt64}";
    let time = std::time::Duration::from_secs(600);
    let delete = context
        .clickhouse
        .delete_rows("cohort_members", condition, time, |delete| {
            let delete = delete.param("team", team).param("cohort", cohort);
            delete.param("version", version)
        });
    match delete.await {
        Ok(_) => Ok(()),
        // The next calculation deletes them too. Doing all again would only add more.
        Err(error) if version != i64::MAX => {
            tracing::warn!(cohort, %error, "cannot delete old members of a cohort");
            Ok(())
        }
        Err(error) => Err(JobError::Retry(error.to_string())),
    }
}

/// Runs the query of a static cohort, or looks for those who match its criteria, and adds the
/// persons that were found.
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
        let Payload {
            cohort,
            team,
            query,
        } = serde_json::from_value(payload)
            .map_err(|_| JobError::Fatal("wrong payload".into()))?;
        let (id, team) = (cohort, TeamId(team));
        let Some(team) = context.teams.by_id(team).await.map_err(retry)? else {
            return Ok(());
        };
        let postgres = &context.postgres;
        let cohort = find(postgres, team.project_id, id).await.map_err(retry)?;
        let cohort = cohort.filter(|cohort| cohort.is_static && !cohort.is_deleted);
        let Some(cohort) = cohort else {
            return Ok(());
        };
        let query = query.as_ref().or(cohort.query.as_ref());
        if query.is_none() && cohort.filters == json!({}) {
            return Ok(());
        }
        let filled = async {
            let ids = match query {
                Some(query) => persons_of(context, team.id, query).await?,
                None => matching(context, &team, id, &cohort).await?,
            };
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
                     SET errors = c.errors + 1, last_error = $3, last_error_at = now(),
                         requested_at = NULL",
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

/// Those who match the criteria of a static cohort now, as if it were a dynamic one.
async fn matching(
    context: &Context,
    team: &Arc<Team>,
    id: i64,
    cohort: &Cohort,
) -> Result<Ids, ApiError> {
    let mut known = Known::load(&context.postgres, team.project_id).await?;
    known.replace(id, &cohort.name, &cohort.filters);
    match search(context, team.clone(), &known, id).await {
        Ok((members, _)) => Ok(Ids {
            column: Column::Person,
            ids: members.iter().map(Uuid::to_string).collect(),
        }),
        Err(Failure::Criteria(text)) => Err(ApiError::invalid("filters", text)),
        Err(Failure::Later(error)) => Err(error),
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

/// Finds out before the cohort is made whether its query can work.
pub async fn check_query(context: &Context, team: TeamId, query: &Value) -> Result<(), ApiError> {
    let query = source(query);
    match query["kind"].as_str() {
        Some("HogQLQuery") => {
            let mut outer = query.clone();
            let text = query["query"].as_str().unwrap_or_default();
            let text = text.trim().trim_end_matches(';');
            outer["query"] = format!("SELECT * FROM (\n{text}\n) LIMIT 0").into();
            let request = QueryRequest {
                query: outer,
                filters_override: None,
                variables_override: None,
                freshness: Freshness::Recalculate,
            };
            let columns = context.query.run(team, request).await?.columns;
            let columns = columns.unwrap_or_default();
            match columns.iter().any(|name| PERSON_COLUMNS.contains(&&**name)) {
                true => Ok(()),
                false => Err(ApiError::invalid(
                    "query",
                    "The query must have a column person_id or distinct_id.",
                )),
            }
        }
        Some("ActorsQuery") => Ok(()),
        _ => {
            let detail = "Persons can come from an SQL query, or from the persons of an insight.";
            Err(ApiError::invalid("query", detail))
        }
    }
}

async fn persons_of(context: &Context, team: TeamId, query: &Value) -> Result<Ids, ApiError> {
    let people = context.query.people(team, source(query)).await?;
    Ok(Ids {
        column: match people.are_distinct_ids {
            true => Column::DistinctId,
            false => Column::Person,
        },
        ids: people.ids,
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
        Some(TICK)
    }

    /// The oldest first, each at most once in an hour, and all of them within the budget.
    /// Broken ones wait longer each time.
    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let error = |error: sqlx::Error| retry(error.into());
        // What is done counts for an hour. What fails has taken time too.
        let spent: i64 = sqlx::query_scalar(
            "SELECT coalesce(sum(duration_ms), 0)::bigint FROM cohort_calculations
             WHERE greatest(calculated_at, last_error_at) > now() - interval '1 hour'",
        )
        .fetch_one(&context.postgres)
        .await
        .map_err(error)?;
        let mut left = BUDGET.as_millis() as i64 - spent;
        // Members of static cohorts change when persons are merged or deleted.
        let due: Vec<(i64, i64, i64)> = sqlx::query_as(
            "SELECT c.id, t.id, coalesce(k.duration_ms, 1000) FROM cohorts c
             JOIN live_teams t ON t.project_id = c.project_id
             LEFT JOIN cohort_calculations k ON k.cohort_id = c.id AND k.team_id = t.id
             CROSS JOIN LATERAL (
                 SELECT greatest(k.calculated_at, k.last_error_at, k.started_at) AS last
             ) AS tried
             WHERE c.deleted_at IS NULL AND (NOT c.is_static OR k.version > 0)
                 -- New ones have a job of their own already.
                 AND (tried.last IS NOT NULL OR c.created_at < now() - interval '10 minutes')
                 AND (tried.last IS NULL OR tried.last < now() - greatest(
                     interval '1 hour',
                     CASE WHEN k.errors > 0
                         THEN interval '30 minutes' * (2 ^ least(k.errors, 8)) END))
             ORDER BY tried.last NULLS FIRST, c.id LIMIT 100",
        )
        .fetch_all(&context.postgres)
        .await
        .map_err(error)?;
        // About as much as fits until the next look, but at least one.
        let mut now = TICK.as_millis() as i64 / 2;
        for (cohort, team, duration) in due {
            if left <= 0 || now <= 0 {
                break;
            }
            left -= duration;
            now -= duration;
            let job = calculation(cohort, TeamId(team));
            context.jobs.enqueue(job).await.map_err(retry)?;
        }
        Ok(())
    }
}
