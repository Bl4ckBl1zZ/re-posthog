//! Reads the `$ai_…` events: numbers per day, model and person, traces, and one trace.

use app_core::auth::{Scope, TeamAccess};
use app_core::clickhouse::{self, Statement};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use app_query::dates::Clock;
use app_query::engine;
use app_query::filters::Scope as Of;
use app_query::hogql::{self, ParamValue, Params};
use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::get;
use chrono::Utc;
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;
use tokio::sync::Semaphore;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

const READ: Scope = Scope::read("query");
/// Queries that run at the same time, for all projects. Others wait.
static ROOM: Semaphore = Semaphore::const_new(6);
/// Only these have a cost, or it would be counted again for the span around them.
const CALLS: &str = "event IN ('$ai_generation', '$ai_embedding')";
/// More than a page can show. The rest is left out, and the answer says so.
const MAX_EVENTS: usize = 2000;
const MAX_FOUND: u64 = 1_000_000_000;
const MAX_ANSWER: u64 = 32 * 1024 * 1024;

pub fn routes() -> OpenApiRouter<Context> {
    let base = "/api/projects/{team_id}/ai";
    OpenApiRouter::new()
        .routes(routes!(overview))
        .routes(routes!(traces))
        .routes(routes!(trace))
        .routes(routes!(event))
        .routes(routes!(events))
        .routes(routes!(sessions))
        .route(&format!("{base}/events"), get(events))
        .route(&format!("{base}/sessions"), get(sessions))
        .route(&format!("{base}/overview"), get(overview))
        .route(&format!("{base}/traces"), get(traces))
        .route(&format!("{base}/traces/{{trace_id}}"), get(trace))
        .route(&format!("{base}/events/{{uuid}}"), get(event))
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Filters {
    /// As in insights: `-7d`, `dStart`, `2026-12-01`. The last 7 days if left out.
    date_from: Option<String>,
    date_to: Option<String>,
    model: Option<String>,
    /// Distinct id.
    user: Option<String>,
    /// Without the project's own people, as its filter for test accounts says.
    #[serde(default)]
    filter_test_accounts: bool,
    /// Only with an error.
    #[serde(default)]
    errors: bool,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct TraceFilters {
    date_from: Option<String>,
    date_to: Option<String>,
    model: Option<String>,
    /// Distinct id.
    user: Option<String>,
    /// Without the project's own people, as its filter for test accounts says.
    #[serde(default)]
    filter_test_accounts: bool,
    #[serde(default)]
    errors: bool,
    /// Part of the name or the id of a trace or session.
    search: Option<String>,
    /// `started`, `cost`, `latency` or `tokens`. The largest come first.
    sort: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct Totals {
    traces: u64,
    generations: u64,
    errors: u64,
    users: u64,
    /// US dollars.
    cost: f64,
    input_tokens: f64,
    output_tokens: f64,
    /// Seconds.
    latency_avg: Option<f64>,
    latency_p95: Option<f64>,
    /// Calls to models without a known price. They are missing in the cost.
    without_cost: u64,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct Day {
    /// In the time zone of the project.
    day: String,
    generations: u64,
    errors: u64,
    cost: f64,
    input_tokens: f64,
    output_tokens: f64,
    latency_p95: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct ModelUse {
    model: String,
    provider: String,
    generations: u64,
    errors: u64,
    cost: f64,
    input_tokens: f64,
    output_tokens: f64,
    latency_avg: Option<f64>,
    latency_p95: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct UserUse {
    distinct_id: String,
    traces: u64,
    generations: u64,
    errors: u64,
    cost: f64,
    last_seen: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct ErrorUse {
    message: String,
    count: u64,
    last_seen: String,
    /// One trace that has it.
    trace_id: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct ToolUse {
    tool: String,
    calls: u64,
    traces: u64,
    users: u64,
    last_seen: String,
}

#[derive(Debug, Serialize, ToSchema)]
struct Overview {
    totals: Totals,
    /// Days without calls are left out.
    days: Vec<Day>,
    /// The most expensive first, at most 100.
    models: Vec<ModelUse>,
    /// The most expensive first, at most 100.
    users: Vec<UserUse>,
    /// The most frequent first, at most 50.
    errors: Vec<ErrorUse>,
    /// Tools that models asked for, the most used first, at most 50.
    tools: Vec<ToolUse>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct Trace {
    id: String,
    name: String,
    session_id: String,
    distinct_id: String,
    started_at: String,
    events: u64,
    generations: u64,
    errors: u64,
    models: Vec<String>,
    cost: f64,
    input_tokens: f64,
    output_tokens: f64,
    /// Seconds.
    latency: f64,
}

#[derive(Debug, Serialize, ToSchema)]
struct TracePage {
    results: Vec<Trace>,
    has_more: bool,
}

/// An event of a trace, without what was said.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct TraceEvent {
    uuid: Uuid,
    event: String,
    timestamp: String,
    span_id: String,
    parent_id: String,
    name: String,
    distinct_id: String,
    model: String,
    provider: String,
    cost: Option<f64>,
    input_tokens: Option<f64>,
    output_tokens: Option<f64>,
    latency: Option<f64>,
    is_error: bool,
    error: String,
}

#[derive(Debug, Serialize, ToSchema)]
struct TraceDetail {
    trace: Trace,
    /// In the order of time. The tree is made from `span_id` and `parent_id`.
    events: Vec<TraceEvent>,
    is_cut: bool,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct EventDetail {
    uuid: Uuid,
    event: String,
    timestamp: String,
    distinct_id: String,
    #[serde(deserialize_with = "json_text")]
    #[schema(value_type = Object)]
    properties: Box<RawValue>,
}

/// ClickHouse gives the properties as a text that holds JSON.
fn json_text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Box<RawValue>, D::Error> {
    let text = String::deserialize(deserializer)?;
    RawValue::from_string(text).map_err(D::Error::custom)
}

pub(crate) fn unreadable(error: clickhouse::Error) -> ApiError {
    if matches!(
        error,
        clickhouse::Error::Rejected {
            code: 241 | 396,
            ..
        }
    ) {
        let text =
            "This is too much, such as very long prompts. Choose a shorter time or fewer rows.";
        return ApiError::Invalid {
            code: "query_limit",
            detail: text.into(),
            attr: None,
        };
    }
    if error.is_temporary() {
        tracing::warn!(%error, "an AI query failed");
        return ApiError::Unavailable("The query took too long. Try a shorter time.".into());
    }
    ApiError::internal(error)
}

fn query<T>(query: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    let query = query.map_err(|error| ApiError::invalid("query", error.body_text()))?;
    Ok(query.0)
}

/// The query that finds the AI events which the filter for test accounts lets through. It can
/// ask for anything that insights can, such as persons and cohorts.
async fn others(
    context: &Context,
    access: &TeamAccess,
    from: &str,
    to: &str,
) -> Result<Option<(String, Params)>, ApiError> {
    let filters = access.team.test_account_filters.as_array();
    if filters.is_none_or(Vec::is_empty) {
        return Ok(None);
    }
    let wrong = |error: hogql::Error| ApiError::invalid("filter_test_accounts", error.message);
    let target = engine::target(context, access.team.clone()).await?;
    let condition = target
        .without_test_accounts("events", Of::Event)
        .map_err(wrong)?;
    let query = format!(
        "SELECT uuid FROM events WHERE startsWith(event, '$ai_') \
         AND timestamp >= toDateTime64('{from}', 6, 'UTC') \
         AND timestamp <= toDateTime64('{to}', 6, 'UTC') AND ({condition})"
    );
    let query = hogql::parse_query(&query).map_err(wrong)?;
    // All of them: the limit is only there because each query has one.
    let options = hogql::Options {
        default_limit: MAX_FOUND,
        max_limit: MAX_FOUND,
        ..hogql::Options::default()
    };
    let compiled = hogql::compile(&query, &target.environment, &options).map_err(wrong)?;
    Ok(Some((compiled.sql, compiled.params)))
}

/// The condition of all queries, and its values.
struct Range {
    team: TeamId,
    timezone: String,
    from: String,
    to: String,
    model: String,
    user: String,
    /// Finds the events that are not of the project's own people.
    others: Option<(String, Params)>,
}

impl Range {
    async fn new(
        context: &Context,
        access: &TeamAccess,
        filters: &Filters,
    ) -> Result<Self, ApiError> {
        let team = &access.team;
        let clock = Clock {
            now: Utc::now(),
            timezone: team.timezone.parse().unwrap_or(chrono_tz::UTC),
            week_starts_monday: team.week_starts_monday,
        };
        let from = filters.date_from.as_deref().unwrap_or("-7d");
        let range = clock
            .range(Some(from), filters.date_to.as_deref(), false)
            .map_err(|text| ApiError::invalid("date_from", format!("`{text}` is not a date.")))?;
        let time = |time: Option<chrono::DateTime<Utc>>, other: &str| {
            time.map_or(other.to_owned(), |time| {
                time.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
            })
        };
        let from = time(range.from, "1970-01-01 00:00:00");
        let to = time(range.to, "2149-01-01 00:00:00");
        let others = match filters.filter_test_accounts {
            true => others(context, access, &from, &to).await?,
            false => None,
        };
        Ok(Self {
            team: team.id,
            timezone: clock.timezone.name().to_owned(),
            from,
            to,
            others,
            model: filters.model.clone().unwrap_or_default(),
            user: filters.user.clone().unwrap_or_default(),
        })
    }

    /// Without the model and the person, which a trace has on some events only.
    fn within(&self) -> String {
        let own = "team_id = {team:Int64} AND startsWith(event, '$ai_') \
         AND events.timestamp >= {from:DateTime64(6, 'UTC')} \
         AND events.timestamp <= {to:DateTime64(6, 'UTC')}";
        match &self.others {
            Some((sql, _)) => format!("{own} AND uuid IN ({sql})"),
            None => own.to_owned(),
        }
    }

    fn condition(&self, only_errors: bool) -> String {
        let errors = if only_errors { " AND ai_is_error" } else { "" };
        format!(
            "{} AND ({{model:String}} = '' OR ai_model = {{model:String}}) \
             AND ({{user:String}} = '' OR distinct_id = {{user:String}}){errors}",
            self.within()
        )
    }

    fn statement<'a>(&self, context: &'a Context, sql: String) -> Statement<'a> {
        let mut statement = statement(context, sql);
        let params = self.others.iter().flat_map(|(_, params)| &params.0);
        for (index, param) in params.enumerate() {
            let name = format!("p{index}");
            statement = match &param.value {
                ParamValue::Text(text) => statement.param(&name, text),
                ParamValue::List(list) => statement.param_array(&name, list),
            };
        }
        statement
            .param("team", self.team.0)
            .param("timezone", &self.timezone)
            .param("from", &self.from)
            .param("to", &self.to)
            .param("model", &self.model)
            .param("user", &self.user)
    }

    async fn rows<T: DeserializeOwned>(
        &self,
        context: &Context,
        sql: String,
    ) -> Result<Vec<T>, ApiError> {
        rows(self.statement(context, sql)).await
    }
}

async fn rows<T: DeserializeOwned>(statement: Statement<'_>) -> Result<Vec<T>, ApiError> {
    let _turn = clickhouse::turn(&ROOM).await?;
    statement.rows().await.map_err(unreadable)
}

fn statement(context: &Context, sql: String) -> Statement<'_> {
    context
        .clickhouse_read
        .statement(sql)
        .setting("output_format_json_quote_64bit_integers", 0)
        .setting("max_memory_usage", 1_u64 << 30)
        .timeout(std::time::Duration::from_secs(30))
        .max_answer(MAX_ANSWER)
}

/// PostHog's paths have the id of an environment here too.
async fn access(
    context: &Context,
    headers: &HeaderMap,
    team: &str,
) -> Result<TeamAccess, ApiError> {
    let team = team.parse().map_err(|_| ApiError::NotFound)?;
    context.auth.team(headers, TeamId(team), READ).await
}

fn iso(column: &str) -> String {
    format!("formatDateTime({column}, '%Y-%m-%dT%H:%i:%S.%fZ', 'UTC')")
}

/// Cost, tokens, latency and errors of AI calls: in all, per day, model and person.
#[utoipa::path(get, path = "/api/projects/{team_id}/ai/overview/", operation_id = "getAiOverview",
    params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = Overview), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn overview(
    State(context): State<Context>,
    Path(team): Path<String>,
    filters: Result<Query<Filters>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<Overview>, ApiError> {
    let access = access(&context, &headers, &team).await?;
    let filters = query(filters)?;
    let range = Range::new(&context, &access, &filters).await?;
    let condition = range.condition(filters.errors);
    let sums = format!(
        "countIf({CALLS}) AS generations, countIf(ai_is_error) AS errors, \
         sumIf(ifNull(ai_cost, 0), {CALLS}) AS cost, \
         sumIf(ifNull(ai_input_tokens, 0), {CALLS}) AS input_tokens, \
         sumIf(ifNull(ai_output_tokens, 0), {CALLS}) AS output_tokens"
    );
    let average = format!("ifNotFinite(avgIf(ai_latency, {CALLS}), NULL) AS latency_avg");
    let p95 = format!("ifNotFinite(quantileIf(0.95)(ai_latency, {CALLS}), NULL) AS latency_p95");
    let from = format!("FROM events FINAL WHERE {condition}");
    let last = iso("max(timestamp)");

    let totals = range.rows(
        &context,
        format!(
            "SELECT uniqExactIf(ai_trace_id, ai_trace_id != '') AS traces, {sums}, \
             uniqExact(distinct_id) AS users, {average}, {p95}, \
             countIf({CALLS} AND ai_cost IS NULL) AS without_cost {from}"
        ),
    );
    let days = range.rows(
        &context,
        format!(
            "SELECT toString(toDate(timestamp, {{timezone:String}})) AS day, {sums}, {p95} \
             {from} GROUP BY day ORDER BY day LIMIT 2000"
        ),
    );
    let models = range.rows(
        &context,
        format!(
            "SELECT ai_model AS model, ai_provider AS provider, {sums}, {average}, {p95} \
             {from} AND {CALLS} GROUP BY model, provider \
             ORDER BY cost DESC, generations DESC, model, provider LIMIT 100"
        ),
    );
    let users = range.rows(
        &context,
        format!(
            "SELECT distinct_id, uniqExactIf(ai_trace_id, ai_trace_id != '') AS traces, {sums}, \
             {last} AS last_seen {from} GROUP BY distinct_id \
             ORDER BY cost DESC, generations DESC, distinct_id LIMIT 100"
        ),
    );
    let errors = range.rows(
        &context,
        format!(
            "SELECT if(JSONExtractString(p_dollar, '$ai_error_normalized') != '', \
                 JSONExtractString(p_dollar, '$ai_error_normalized'), \
                 substringUTF8({ERROR}, 1, 300)) AS message, \
             count() AS count, {last} AS last_seen, any(ai_trace_id) AS trace_id \
             {from} AND ai_is_error GROUP BY message ORDER BY count DESC, message LIMIT 50"
        ),
    );
    let tools = range.rows(
        &context,
        format!(
            "SELECT arrayJoin(splitByChar(',', JSONExtractString(p_dollar, '$ai_tools_called'))) \
                 AS tool, count() AS calls, uniqExactIf(ai_trace_id, ai_trace_id != '') AS traces, \
                 uniqExact(distinct_id) AS users, {last} AS last_seen {from} \
             AND event = '$ai_generation' \
             AND JSONExtractString(p_dollar, '$ai_tools_called') != '' \
             GROUP BY tool ORDER BY calls DESC, tool LIMIT 50"
        ),
    );
    // One after the other in two rows, as ClickHouse has little memory.
    let (totals, days, models) = tokio::try_join!(totals, days, models)?;
    let (users, errors, tools) = tokio::try_join!(users, errors, tools)?;
    let missing = || ApiError::internal("no totals");
    Ok(Json(Overview {
        totals: totals.into_iter().next().ok_or_else(missing)?,
        days,
        models,
        users,
        errors,
        tools,
    }))
}

/// The text, or the message inside of an object. Like all here it reads `p_dollar`, which has
/// the properties without prompts and answers: those can be too large to read for a list.
const ERROR: &str = "multiIf(JSONType(p_dollar, '$ai_error') = 'String', \
    JSONExtractString(p_dollar, '$ai_error'), \
    JSONExtractString(p_dollar, '$ai_error', 'message') != '', \
    JSONExtractString(p_dollar, '$ai_error', 'message'), \
    JSONExtractRaw(p_dollar, '$ai_error') IN ('', 'null'), 'Unknown error', \
    JSONExtractRaw(p_dollar, '$ai_error'))";

/// The first name that is there.
const NAME: &str = "coalesce(nullIf(JSONExtractString(p_dollar, '$ai_span_name'), ''), \
    nullIf(JSONExtractString(p_dollar, '$ai_trace_name'), ''), '')";

/// The columns of [`Trace`], for events grouped by trace. The time of a trace is that of
/// its `$ai_trace` event, or the sum of what has no parent.
fn trace_columns() -> String {
    let parent = "ifNull(p_ai_parent_id, '')";
    let started = iso("min(timestamp)");
    format!(
        "ai_trace_id AS id, \
         argMinIf(called, (event != '$ai_trace', timestamp), called != '') AS name, \
         anyIf(ai_session_id, ai_session_id != '') AS session_id, \
         argMin(person, timestamp) AS distinct_id, {started} AS started_at, \
         count() AS events, countIf({CALLS}) AS generations, countIf(ai_is_error) AS errors, \
         arraySort(groupUniqArrayIf(20)(ai_model, ai_model != '')) AS models, \
         sumIf(ifNull(ai_cost, 0), {CALLS}) AS cost, \
         sumIf(ifNull(ai_input_tokens, 0), {CALLS}) AS input_tokens, \
         sumIf(ifNull(ai_output_tokens, 0), {CALLS}) AS output_tokens, \
         if(maxIf(ifNull(ai_latency, 0), event = '$ai_trace') > 0, \
            maxIf(ifNull(ai_latency, 0), event = '$ai_trace'), \
            sumIf(ifNull(ai_latency, 0), {parent} IN ('', ai_trace_id))) AS latency"
    )
}

/// Traces, one page at a time.
#[utoipa::path(get, path = "/api/projects/{team_id}/ai/traces/", operation_id = "listAiTraces",
    params(("team_id" = i64, Path), TraceFilters),
    responses((status = 200, body = TracePage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn traces(
    State(context): State<Context>,
    Path(team): Path<String>,
    filters: Result<Query<TraceFilters>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<TracePage>, ApiError> {
    let access = access(&context, &headers, &team).await?;
    let filters = query(filters)?;
    let sort = match filters.sort.as_deref() {
        None | Some("started") => "min(timestamp)",
        Some("cost") => "cost",
        Some("latency") => "latency",
        Some("tokens") => "input_tokens + output_tokens",
        Some(_) => {
            let text = "Must be started, cost, latency or tokens.";
            return Err(ApiError::invalid("sort", text));
        }
    };
    let limit = filters.limit.unwrap_or(50).clamp(1, 200);
    let offset = filters.offset.unwrap_or(0);
    if offset > 10_000 {
        return Err(ApiError::invalid("offset", "Must be at most 10000."));
    }
    let range = Range::new(
        &context,
        &access,
        &Filters {
            date_from: filters.date_from,
            date_to: filters.date_to,
            model: filters.model,
            user: filters.user,
            filter_test_accounts: filters.filter_test_accounts,
            errors: filters.errors,
        },
    )
    .await?;
    // Of the whole trace, also if only one of its events is what is looked for.
    let errors = if filters.errors { "AND errors > 0" } else { "" };
    let sql = format!(
        "SELECT {columns} FROM (SELECT event, timestamp, p_ai_parent_id, ai_trace_id, ai_session_id, ai_model, ai_cost, \
             ai_input_tokens, ai_output_tokens, ai_latency, ai_is_error, {NAME} AS called, distinct_id AS person \
             FROM events FINAL WHERE {within} AND ai_trace_id != '') \
         GROUP BY ai_trace_id \
         HAVING ({{model:String}} = '' OR has(models, {{model:String}})) \
             AND ({{user:String}} = '' OR countIf(person = {{user:String}}) > 0) {errors} \
             AND ({{search:String}} = '' \
                 OR positionCaseInsensitiveUTF8(name, {{search:String}}) > 0 \
                 OR id = {{search:String}} OR session_id = {{search:String}}) \
         ORDER BY {sort} DESC, id LIMIT {more} OFFSET {offset}",
        columns = trace_columns(),
        within = range.within(),
        more = limit + 1,
    );
    let statement = range.statement(&context, sql);
    let statement = statement.param("search", filters.search.unwrap_or_default().trim());
    let mut results: Vec<Trace> = rows(statement).await?;
    let has_more = results.len() > limit as usize;
    results.truncate(limit as usize);
    Ok(Json(TracePage { results, has_more }))
}

/// One trace with all its events, without prompts and answers.
#[utoipa::path(get, path = "/api/projects/{team_id}/ai/traces/{trace_id}/",
    operation_id = "getAiTrace", params(("team_id" = i64, Path), ("trace_id" = String, Path)),
    responses((status = 200, body = TraceDetail), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn trace(
    State(context): State<Context>,
    Path((team, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<TraceDetail>, ApiError> {
    let access = access(&context, &headers, &team).await?;
    if id.is_empty() || id.len() > 1000 {
        return Err(ApiError::NotFound);
    }
    let team = access.team.id.0;
    let condition = "team_id = {team:Int64} AND startsWith(event, '$ai_') \
        AND p_ai_trace_id = {id:String}";
    let summary = format!(
        "SELECT {} FROM (SELECT event, timestamp, p_ai_parent_id, ai_trace_id, ai_session_id, ai_model, ai_cost, \
             ai_input_tokens, ai_output_tokens, ai_latency, ai_is_error, {NAME} AS called, distinct_id AS person \
             FROM events FINAL WHERE {condition}) GROUP BY ai_trace_id",
        trace_columns()
    );
    let text = |key: &str| format!("JSONExtractString(p_dollar, '{key}')");
    let events = format!(
        "SELECT uuid, event, {time} AS timestamp, \
             if({span} != '', {span}, {generation}) AS span_id, {parent} AS parent_id, \
             {NAME} AS name, distinct_id, ai_model AS model, ai_provider AS provider, \
             ai_cost AS cost, ai_input_tokens AS input_tokens, \
             ai_output_tokens AS output_tokens, ai_latency AS latency, ai_is_error AS is_error, \
             if(ai_is_error, substringUTF8({ERROR}, 1, 2000), '') AS error \
         FROM events FINAL WHERE {condition} ORDER BY events.timestamp, uuid LIMIT {more}",
        time = iso("events.timestamp"),
        span = text("$ai_span_id"),
        generation = text("$ai_generation_id"),
        parent = "ifNull(p_ai_parent_id, '')",
        more = MAX_EVENTS + 1,
    );
    let summary = statement(&context, summary)
        .param("team", team)
        .param("id", &id);
    let events = statement(&context, events)
        .param("team", team)
        .param("id", &id);
    let (traces, mut events) =
        tokio::try_join!(rows::<Trace>(summary), rows::<TraceEvent>(events))?;
    let is_cut = events.len() > MAX_EVENTS;
    events.truncate(MAX_EVENTS);
    Ok(Json(TraceDetail {
        trace: traces.into_iter().next().ok_or(ApiError::NotFound)?,
        events,
        is_cut,
    }))
}

/// One AI event with everything it has: prompts, answers and tools.
#[utoipa::path(get, path = "/api/projects/{team_id}/ai/events/{uuid}/",
    operation_id = "getAiEvent", params(("team_id" = i64, Path), ("uuid" = Uuid, Path)),
    responses((status = 200, body = EventDetail), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn event(
    State(context): State<Context>,
    Path((team, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<EventDetail>, ApiError> {
    let access = access(&context, &headers, &team).await?;
    let id: Uuid = id.parse().map_err(|_| ApiError::NotFound)?;
    // `FINAL` would read the texts of all events around it. This finds the newest version and
    // then reads only that.
    let which = "team_id = {team:Int64} AND uuid = {id:UUID} AND startsWith(event, '$ai_')";
    let sql = format!(
        "SELECT uuid, event, {} AS timestamp, distinct_id, properties FROM events \
         WHERE {which} AND (toDate(events.timestamp), event, distinct_id, version) IN ( \
             SELECT toDate(events.timestamp), event, distinct_id, version FROM events \
             WHERE {which} ORDER BY version DESC LIMIT 1) LIMIT 1",
        iso("events.timestamp")
    );
    let statement = statement(&context, sql).param("team", access.team.id.0);
    let rows: Vec<EventDetail> = rows(statement.param("id", id)).await?;
    rows.into_iter().next().map(Json).ok_or(ApiError::NotFound)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct EventFilters {
    date_from: Option<String>,
    date_to: Option<String>,
    model: Option<String>,
    /// Distinct id.
    user: Option<String>,
    /// Without the project's own people, as its filter for test accounts says.
    #[serde(default)]
    filter_test_accounts: bool,
    #[serde(default)]
    errors: bool,
    /// `$ai_generation` if left out. Also `$ai_feedback` and `$ai_metric`.
    event: Option<String>,
    /// Of one trace.
    trace_id: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct EventRow {
    uuid: Uuid,
    event: String,
    timestamp: String,
    trace_id: String,
    name: String,
    distinct_id: String,
    model: String,
    provider: String,
    cost: Option<f64>,
    input_tokens: Option<f64>,
    output_tokens: Option<f64>,
    latency: Option<f64>,
    is_error: bool,
    /// The text of `$ai_feedback`, or name and value of `$ai_metric`.
    text: String,
}

#[derive(Debug, Serialize, ToSchema)]
struct EventPage {
    results: Vec<EventRow>,
    has_more: bool,
}

fn place(limit: Option<u32>, offset: Option<u32>) -> Result<(u32, u32), ApiError> {
    let offset = offset.unwrap_or(0);
    if offset > 10_000 {
        return Err(ApiError::invalid("offset", "Must be at most 10000."));
    }
    Ok((limit.unwrap_or(50).clamp(1, 200), offset))
}

/// Single AI events, the newest first: generations, embeddings, feedback or metrics.
#[utoipa::path(get, path = "/api/projects/{team_id}/ai/events/", operation_id = "listAiEvents",
    params(("team_id" = i64, Path), EventFilters),
    responses((status = 200, body = EventPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn events(
    State(context): State<Context>,
    Path(team): Path<String>,
    filters: Result<Query<EventFilters>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<EventPage>, ApiError> {
    let access = access(&context, &headers, &team).await?;
    let filters = query(filters)?;
    let (limit, offset) = place(filters.limit, filters.offset)?;
    let name = filters.event.unwrap_or_else(|| "$ai_generation".into());
    if !name.starts_with("$ai_") {
        return Err(ApiError::invalid("event", "Must start with $ai_."));
    }
    let range = Range::new(
        &context,
        &access,
        &Filters {
            date_from: filters.date_from,
            date_to: filters.date_to,
            model: filters.model,
            user: filters.user,
            filter_test_accounts: filters.filter_test_accounts,
            errors: filters.errors,
        },
    )
    .await?;
    let text = |key: &str| format!("JSONExtractString(p_dollar, '{key}')");
    // Sorted without the properties, which are read for one page only.
    let sql = format!(
        "SELECT uuid, event, {time} AS timestamp, ai_trace_id AS trace_id, {NAME} AS name, \
             distinct_id, ai_model AS model, ai_provider AS provider, ai_cost AS cost, \
             ai_input_tokens AS input_tokens, ai_output_tokens AS output_tokens, \
             ai_latency AS latency, ai_is_error AS is_error, \
             multiIf(event = '$ai_feedback', {feedback}, event = '$ai_metric', \
                 concat({metric}, ': ', trim(BOTH '\"' FROM JSONExtractRaw(p_dollar, '$ai_metric_value'))), \
                 '') AS text \
         FROM events FINAL WHERE {condition} AND event = {{event:String}} \
             AND ({{trace:String}} = '' OR ai_trace_id = {{trace:String}}) \
         ORDER BY events.timestamp DESC, uuid LIMIT {more} OFFSET {offset}",
        time = iso("events.timestamp"),
        feedback = text("$ai_feedback_text"),
        metric = text("$ai_metric_name"),
        condition = range.condition(filters.errors),
        more = limit + 1,
    );
    let statement = range.statement(&context, sql).param("event", name);
    let statement = statement.param("trace", filters.trace_id.unwrap_or_default());
    let mut results: Vec<EventRow> = rows(statement).await?;
    let has_more = results.len() > limit as usize;
    results.truncate(limit as usize);
    Ok(Json(EventPage { results, has_more }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct SessionFilters {
    date_from: Option<String>,
    date_to: Option<String>,
    model: Option<String>,
    /// Distinct id.
    user: Option<String>,
    /// Without the project's own people, as its filter for test accounts says.
    #[serde(default)]
    filter_test_accounts: bool,
    limit: Option<u32>,
    offset: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct Session {
    id: String,
    distinct_id: String,
    traces: u64,
    generations: u64,
    errors: u64,
    cost: f64,
    started_at: String,
    last_seen: String,
}

#[derive(Debug, Serialize, ToSchema)]
struct SessionPage {
    results: Vec<Session>,
    has_more: bool,
}

/// Traces with the same `$ai_session_id`, such as one conversation. Newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/ai/sessions/", operation_id = "listAiSessions",
    params(("team_id" = i64, Path), SessionFilters),
    responses((status = 200, body = SessionPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn sessions(
    State(context): State<Context>,
    Path(team): Path<String>,
    filters: Result<Query<SessionFilters>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<SessionPage>, ApiError> {
    let access = access(&context, &headers, &team).await?;
    let filters = query(filters)?;
    let (limit, offset) = place(filters.limit, filters.offset)?;
    let range = Range::new(
        &context,
        &access,
        &Filters {
            date_from: filters.date_from,
            date_to: filters.date_to,
            model: filters.model,
            user: filters.user,
            filter_test_accounts: filters.filter_test_accounts,
            errors: false,
        },
    )
    .await?;
    // Often only one event of a trace has the session, so traces come first.
    let sql = format!(
        "SELECT session AS id, argMin(person, first) AS distinct_id, count() AS traces, \
             sum(calls) AS generations, sum(failed) AS errors, sum(spent) AS cost, \
             {started} AS started_at, {ended} AS last_seen \
         FROM (SELECT anyIf(ai_session_id, ai_session_id != '') AS session, \
                 argMin(distinct_id, timestamp) AS person, min(timestamp) AS first, \
                 max(timestamp) AS last, countIf({CALLS}) AS calls, \
                 countIf(ai_is_error) AS failed, sumIf(ifNull(ai_cost, 0), {CALLS}) AS spent \
             FROM events FINAL WHERE {within} AND ai_trace_id != '' GROUP BY ai_trace_id \
             HAVING session != '' AND ({{model:String}} = '' \
                 OR countIf(ai_model = {{model:String}}) > 0)) \
         GROUP BY session HAVING {{user:String}} = '' OR distinct_id = {{user:String}} \
         ORDER BY max(last) DESC, id LIMIT {more} OFFSET {offset}",
        started = iso("min(first)"),
        ended = iso("max(last)"),
        within = range.within(),
        more = limit + 1,
    );
    let mut results: Vec<Session> = range.rows(&context, sql).await?;
    let has_more = results.len() > limit as usize;
    results.truncate(limit as usize);
    Ok(Json(SessionPage { results, has_more }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use app_core::testing;

    use super::*;

    #[tokio::test]
    async fn queries_wait_for_their_turn() {
        #[derive(Deserialize)]
        struct One {
            n: u8,
        }
        let context = testing::context();
        let ask = || rows::<One>(statement(&context, "SELECT 1 AS n".into()));
        let places = ROOM.available_permits() as u32;
        let all = ROOM.acquire_many(places).await.unwrap();
        let second = std::time::Duration::from_secs(1);
        let waits = tokio::time::timeout(second, ask()).await;
        assert!(waits.is_err());
        drop(all);
        assert_eq!(ask().await.unwrap()[0].n, 1);
    }
}
