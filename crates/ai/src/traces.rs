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
use chrono::{NaiveDateTime, TimeDelta, Utc};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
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
        .routes(routes!(users))
        .routes(routes!(errors))
        .routes(routes!(tools))
        .routes(routes!(tool_order))
        .routes(routes!(previews))
        .route(&format!("{base}/events"), get(events))
        .route(&format!("{base}/sessions"), get(sessions))
        .route(&format!("{base}/users"), get(users))
        .route(&format!("{base}/errors"), get(errors))
        .route(&format!("{base}/tools"), get(tools))
        .route(&format!("{base}/tools/order"), get(tool_order))
        .route(&format!("{base}/previews"), get(previews))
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
    /// Property filters as in insights, as JSON: `[{"key": "plan", "value": ["pro"],
    /// "operator": "exact", "type": "person"}]`.
    properties: Option<String>,
    /// Only with this error, as the list of errors writes it.
    error: Option<String>,
    /// Only where a model asked for this tool.
    tool: Option<String>,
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
    /// Property filters as in insights, as JSON: `[{"key": "plan", "value": ["pro"],
    /// "operator": "exact", "type": "person"}]`.
    properties: Option<String>,
    /// Only with this error, as the list of errors writes it.
    error: Option<String>,
    /// Only where a model asked for this tool.
    tool: Option<String>,
    /// Only of this session.
    session: Option<String>,
    /// Part of the name or the id of a trace or session.
    search: Option<String>,
    /// `started`, `cost`, `latency` or `tokens`. The largest come first.
    sort: Option<String>,
    /// The smallest first.
    #[serde(default)]
    ascending: bool,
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
    /// Tools that models asked for, at most 20.
    tools: Vec<String>,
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
    /// SDKs send an event when a step is over, OpenTelemetry says when it began.
    started_at: String,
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

/// What the JSON of an event must have somewhere if this filter lets it through. To look for a word
/// in the text costs much less than to read a property out of it, which prompts make long. Only
/// letters and digits, since JSON can write all others in another way.
fn word_in_event(filter: &Value) -> Option<&str> {
    let is_of_event = matches!(filter["type"].as_str(), None | Some("event"));
    // Those are calculated, and the event does not have them.
    let is_stored = !filter["key"].as_str()?.starts_with("$virt_");
    let value = match &filter["value"] {
        Value::Array(list) if list.len() == 1 => &list[0],
        value => value,
    };
    let word = value.as_str()?;
    let is_plain = word.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ');
    let is_word = !word.is_empty() && is_plain;
    let is_text = filter["operator"] == "icontains";
    (is_of_event && is_stored && is_text && is_word).then_some(word)
}

/// Whether a filter looks into texts, which takes long when they are prompts.
fn reads_texts(filters: &Filters) -> bool {
    let text = filters.properties.as_deref().unwrap_or_default();
    let list: Vec<Value> = serde_json::from_str(text).unwrap_or_default();
    let is_text = |filter: &Value| {
        let operator = filter["operator"].as_str().unwrap_or_default();
        operator.ends_with("icontains") || operator.ends_with("regex")
    };
    list.iter().any(is_text)
}

/// The query that finds the AI events which the filter for test accounts and the filters of
/// the page let through. They can ask for anything that insights can, such as persons and
/// cohorts.
async fn matching(
    context: &Context,
    access: &TeamAccess,
    from: &str,
    to: &str,
    filters: &Filters,
) -> Result<Option<(String, Params)>, ApiError> {
    let own = access.team.test_account_filters.as_array();
    let without_own = filters.filter_test_accounts && own.is_some_and(|all| !all.is_empty());
    let properties = filters
        .properties
        .as_deref()
        .filter(|text| !text.is_empty());
    let properties = properties.unwrap_or("[]");
    let properties: Value = serde_json::from_str(properties)
        .map_err(|_| ApiError::invalid("properties", "Must be JSON."))?;
    let chosen = properties
        .as_array()
        .ok_or_else(|| ApiError::invalid("properties", "Must be a list of filters."))?;
    if chosen.is_empty() && !without_own {
        return Ok(None);
    }
    let attr = match chosen.is_empty() {
        true => "filter_test_accounts",
        false => "properties",
    };
    let wrong = |error: hogql::Error| ApiError::invalid(attr, error.message);
    let target = engine::target(context, access.team.clone()).await?;
    let mut conditions = Vec::new();
    if without_own {
        let condition = target.without_test_accounts("events", Of::Event);
        conditions.push(format!("({})", condition.map_err(wrong)?));
    }
    if !chosen.is_empty() {
        let condition = target.filter("events", Of::Event, &properties);
        conditions.push(format!("({})", condition.map_err(wrong)?));
        for word in chosen.iter().filter_map(word_in_event) {
            conditions.insert(0, format!("toString(properties) ILIKE '%{word}%'"));
        }
    }
    let query = format!(
        "SELECT uuid FROM events WHERE startsWith(event, '$ai_') \
         AND timestamp >= toDateTime64('{from}', 6, 'UTC') \
         AND timestamp <= toDateTime64('{to}', 6, 'UTC') AND {}",
        conditions.join(" AND ")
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

/// The AI events of the project in the time that is asked for.
const PERIOD: &str = "team_id = {team:Int64} AND startsWith(event, '$ai_') \
    AND events.timestamp >= {from:DateTime64(6, 'UTC')} \
    AND events.timestamp <= {to:DateTime64(6, 'UTC')}";

/// The condition of all queries, and its values.
struct Range {
    team: TeamId,
    timezone: String,
    from: String,
    to: String,
    model: String,
    user: String,
    error: String,
    tool: String,
    errors: bool,
    /// Finds the events that the property filters let through.
    matching: Option<(String, Params)>,
    /// Whether there are filters of the page besides that for test accounts.
    is_filtered: bool,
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
        let matching = matching(context, access, &from, &to, filters).await?;
        let properties = filters.properties.as_deref().unwrap_or_default().trim();
        Ok(Self {
            team: team.id,
            timezone: clock.timezone.name().to_owned(),
            from,
            to,
            matching,
            is_filtered: !["", "[]"].contains(&properties),
            errors: filters.errors,
            error: filters.error.clone().unwrap_or_default(),
            tool: filters.tool.clone().unwrap_or_default(),
            model: filters.model.clone().unwrap_or_default(),
            user: filters.user.clone().unwrap_or_default(),
        })
    }

    /// When the newest eighth of the time begins, as `started_at` of traces and as `from`.
    fn newest(&self) -> Option<(String, String)> {
        let time = |text: &str| {
            let time = NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f");
            time.ok().map(|time| time.and_utc())
        };
        let (from, to) = (time(&self.from)?, time(&self.to)?.min(Utc::now()));
        let length = to - from;
        let is_long = length > TimeDelta::days(2) && length < TimeDelta::days(400);
        let since = to - length / 8;
        let text = |format| since.format(format).to_string();
        is_long.then(|| {
            (
                text("%Y-%m-%dT%H:%M:%S%.6fZ"),
                text("%Y-%m-%d %H:%M:%S%.6f"),
            )
        })
    }

    /// The property filters, for single events.
    fn matches(&self) -> String {
        let sql = self.matching.as_ref().map(|(sql, _)| sql);
        sql.map_or(String::new(), |sql| format!(" AND uuid IN ({sql})"))
    }

    fn has_error(&self) -> String {
        match self.error.as_str() {
            "" => String::new(),
            _ => format!(" AND ai_is_error AND {} = {{error:String}}", message()),
        }
    }

    fn has_tool(&self) -> String {
        match self.tool.as_str() {
            "" => String::new(),
            _ => format!(" AND has({TOOLS}, {{tool:String}})"),
        }
    }

    /// The events of traces. Without the model and the person, which a trace has on some
    /// events only. A trace that has what is looked for in one event is there with all its
    /// events, or its numbers would be wrong.
    fn within(&self) -> String {
        if !self.is_filtered && self.error.is_empty() && self.tool.is_empty() {
            return format!("{PERIOD}{}", self.matches());
        }
        let mut within = PERIOD.to_owned();
        for condition in [self.matches(), self.has_error(), self.has_tool()] {
            if !condition.is_empty() {
                within.push_str(&format!(
                    " AND ai_trace_id IN (SELECT ai_trace_id FROM events WHERE {PERIOD} \
                     AND ai_trace_id != ''{condition})"
                ));
            }
        }
        within
    }

    /// Single events.
    fn condition(&self) -> String {
        let errors = if self.errors { " AND ai_is_error" } else { "" };
        format!(
            "{PERIOD} AND ({{model:String}} = '' OR ai_model = {{model:String}}) \
             AND ({{user:String}} = '' OR distinct_id = {{user:String}}){}{}{}{errors}",
            self.matches(),
            self.has_error(),
            self.has_tool(),
        )
    }

    fn statement<'a>(&self, context: &'a Context, sql: String) -> Statement<'a> {
        let mut statement = statement(context, sql);
        let params = self.matching.iter().flat_map(|(_, params)| &params.0);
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
            .param("error", &self.error)
            .param("tool", &self.tool)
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

fn direction(ascending: bool) -> &'static str {
    if ascending { "ASC" } else { "DESC" }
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
    let condition = range.condition();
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
            "SELECT {message} AS message, count() AS count, {last} AS last_seen, any(ai_trace_id) AS trace_id \
             {from} AND ai_is_error GROUP BY message ORDER BY count DESC, message LIMIT 50",
            message = message()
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

/// The error as lists show it: without numbers and ids, if the ingestion found some.
fn message() -> String {
    let normalized = "JSONExtractString(p_dollar, '$ai_error_normalized')";
    format!("if({normalized} != '', {normalized}, substringUTF8({ERROR}, 1, 300))")
}

/// The names of the tools that a model asked for, with repetitions.
const TOOLS: &str = "arrayFilter(name -> name != '', \
    splitByChar(',', JSONExtractString(p_dollar, '$ai_tools_called')))";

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
         arraySlice(arraySort(arrayDistinct(arrayFlatten(groupArray(asked)))), 1, 20) AS tools, \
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
    let of_events = Filters {
        date_from: filters.date_from,
        date_to: filters.date_to,
        model: filters.model,
        user: filters.user,
        filter_test_accounts: filters.filter_test_accounts,
        errors: filters.errors,
        properties: filters.properties,
        error: filters.error,
        tool: filters.tool,
    };
    let mut range = Range::new(&context, &access, &of_events).await?;
    // Of the whole trace, also if only one of its events is what is looked for.
    let errors = if filters.errors { "AND errors > 0" } else { "" };
    let order = direction(filters.ascending);
    let sql = |range: &Range| {
        format!(
            "SELECT {columns} FROM (SELECT event, timestamp, p_ai_parent_id, ai_trace_id, ai_session_id, ai_model, ai_cost, \
             ai_input_tokens, ai_output_tokens, ai_latency, ai_is_error, {NAME} AS called, {TOOLS} AS asked, distinct_id AS person \
             FROM events FINAL WHERE {within} AND ai_trace_id != '') \
         GROUP BY ai_trace_id \
         HAVING ({{model:String}} = '' OR has(models, {{model:String}})) \
             AND ({{user:String}} = '' OR countIf(person = {{user:String}}) > 0) {errors} \
             AND ({{session:String}} = '' OR session_id = {{session:String}}) \
             AND ({{search:String}} = '' \
                 OR positionCaseInsensitiveUTF8(name, {{search:String}}) > 0 \
                 OR id = {{search:String}} OR session_id = {{search:String}}) \
         ORDER BY {sort} {order}, id LIMIT {more} OFFSET {offset}",
            columns = trace_columns(),
            within = range.within(),
            more = limit + 1,
        )
    };
    let search = filters.search.unwrap_or_default();
    let session = filters.session.unwrap_or_default();
    let ask = |range: &Range| {
        let statement = range.statement(&context, sql(range));
        let statement = statement.param("search", search.trim());
        statement.param("session", &session)
    };
    let mut found = None;
    let is_newest_first = matches!(filters.sort.as_deref(), None | Some("started"));
    if is_newest_first && !filters.ascending && reads_texts(&of_events) {
        // Most words that somebody looks for are in many prompts, so the newest events have enough
        // of them. A trace that began since then has no event before, so none is missing.
        if let Some((since, from)) = range.newest() {
            let newest = matching(&context, &access, &from, &range.to, &of_events).await?;
            let all = std::mem::replace(&mut range.matching, newest);
            let results: Vec<Trace> = rows(ask(&range)).await?;
            let is_since = |trace: &Trace| trace.started_at >= since;
            let is_enough = results.len() > limit as usize && results.iter().all(is_since);
            found = is_enough.then_some(results);
            range.matching = all;
        }
    }
    let mut results = match found {
        Some(results) => results,
        None => rows(ask(&range)).await?,
    };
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
             ai_input_tokens, ai_output_tokens, ai_latency, ai_is_error, {NAME} AS called, {TOOLS} AS asked, distinct_id AS person \
             FROM events FINAL WHERE {condition}) GROUP BY ai_trace_id",
        trace_columns()
    );
    let text = |key: &str| format!("JSONExtractString(p_dollar, '{key}')");
    let events = format!(
        "SELECT uuid, event, {time} AS timestamp, {started} AS started_at, \
             if({span} != '', {span}, {generation}) AS span_id, {parent} AS parent_id, \
             {NAME} AS name, distinct_id, ai_model AS model, ai_provider AS provider, \
             ai_cost AS cost, ai_input_tokens AS input_tokens, \
             ai_output_tokens AS output_tokens, ai_latency AS latency, ai_is_error AS is_error, \
             if(ai_is_error, substringUTF8({ERROR}, 1, 2000), '') AS error \
         FROM events FINAL WHERE {condition} ORDER BY events.timestamp, uuid LIMIT {more}",
        time = iso("events.timestamp"),
        started = iso(&format!(
            "if({source} = 'otel', events.timestamp, \
                 events.timestamp - toIntervalMillisecond(round(ifNull(ai_latency, 0) * 1000)))",
            source = text("$ai_ingestion_source"),
        )),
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
    /// Property filters as in insights, as JSON: `[{"key": "plan", "value": ["pro"],
    /// "operator": "exact", "type": "person"}]`.
    properties: Option<String>,
    /// Only with this error, as the list of errors writes it.
    error: Option<String>,
    /// Only where a model asked for this tool.
    tool: Option<String>,
    /// Of one trace.
    trace_id: Option<String>,
    /// `time`, `cost`, `latency`, `tokens` or `model`. The largest come first.
    sort: Option<String>,
    /// The smallest first.
    #[serde(default)]
    ascending: bool,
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
    error: String,
    /// Tools that the model asked for.
    tools: Vec<String>,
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
    let sort = match filters.sort.as_deref() {
        None | Some("time") => "events.timestamp",
        // Unknown ones last, in both directions.
        Some("cost") => "ai_cost",
        Some("latency") => "ai_latency",
        Some("tokens") => "ifNull(ai_input_tokens, 0) + ifNull(ai_output_tokens, 0)",
        Some("model") => "ai_model",
        Some(_) => {
            let text = "Must be time, cost, latency, tokens or model.";
            return Err(ApiError::invalid("sort", text));
        }
    };
    let order = direction(filters.ascending);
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
            properties: filters.properties,
            error: filters.error,
            tool: filters.tool,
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
             if(ai_is_error, substringUTF8({ERROR}, 1, 2000), '') AS error, {TOOLS} AS tools, \
             multiIf(event = '$ai_feedback', {feedback}, event = '$ai_metric', \
                 concat({metric}, ': ', trim(BOTH '\"' FROM JSONExtractRaw(p_dollar, '$ai_metric_value'))), \
                 '') AS text \
         FROM events FINAL WHERE {condition} AND event = {{event:String}} \
             AND ({{trace:String}} = '' OR ai_trace_id = {{trace:String}}) \
         ORDER BY {sort} {order} NULLS LAST, events.timestamp DESC, uuid \
         LIMIT {more} OFFSET {offset}",
        time = iso("events.timestamp"),
        feedback = text("$ai_feedback_text"),
        metric = text("$ai_metric_name"),
        condition = range.condition(),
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
    /// Only with an error.
    #[serde(default)]
    errors: bool,
    /// Property filters as in insights, as JSON: `[{"key": "plan", "value": ["pro"],
    /// "operator": "exact", "type": "person"}]`.
    properties: Option<String>,
    /// Only with this error, as the list of errors writes it.
    error: Option<String>,
    /// Only where a model asked for this tool.
    tool: Option<String>,
    /// Only this session.
    session: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct Session {
    /// The name of its first trace that has one.
    name: String,
    /// Seconds, of all its traces.
    latency: f64,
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
            errors: filters.errors,
            properties: filters.properties,
            error: filters.error,
            tool: filters.tool,
        },
    )
    .await?;
    // Often only one event of a trace has the session, so traces come first.
    let sql = format!(
        "SELECT session AS id, argMinIf(called, first, called != '') AS name, \
             sum(took) AS latency, argMin(person, first) AS distinct_id, count() AS traces, \
             sum(calls) AS generations, sum(failed) AS errors, sum(spent) AS cost, \
             {started} AS started_at, {ended} AS last_seen \
         FROM (SELECT anyIf(ai_session_id, ai_session_id != '') AS session, \
                 argMin(distinct_id, timestamp) AS person, min(timestamp) AS first, \
                 max(timestamp) AS last, countIf({CALLS}) AS calls, \
                 countIf(ai_is_error) AS failed, sumIf(ifNull(ai_cost, 0), {CALLS}) AS spent, \
                 argMinIf({NAME}, (event != '$ai_trace', timestamp), {NAME} != '') AS called, \
                 if(maxIf(ifNull(ai_latency, 0), event = '$ai_trace') > 0, \
                    maxIf(ifNull(ai_latency, 0), event = '$ai_trace'), \
                    sumIf(ifNull(ai_latency, 0), \
                        ifNull(p_ai_parent_id, '') IN ('', ai_trace_id))) AS took \
             FROM events FINAL WHERE {within} AND ai_trace_id != '' GROUP BY ai_trace_id \
             HAVING session != '' AND ({{model:String}} = '' \
                 OR countIf(ai_model = {{model:String}}) > 0)) \
         GROUP BY session HAVING ({{user:String}} = '' OR distinct_id = {{user:String}}) \
             AND ({{session:String}} = '' OR id = {{session:String}}){errors} \
         ORDER BY max(last) DESC, id LIMIT {more} OFFSET {offset}",
        started = iso("min(first)"),
        ended = iso("max(last)"),
        within = range.within(),
        errors = if range.errors { " AND errors > 0" } else { "" },
        more = limit + 1,
    );
    let statement = range.statement(&context, sql);
    let statement = statement.param("session", filters.session.unwrap_or_default());
    let mut results: Vec<Session> = rows(statement).await?;
    let has_more = results.len() > limit as usize;
    results.truncate(limit as usize);
    Ok(Json(SessionPage { results, has_more }))
}

/// How the lists of users, errors and tools are sorted and cut, besides [`Filters`].
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct ListFilters {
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
    /// Property filters as in insights, as JSON: `[{"key": "plan", "value": ["pro"],
    /// "operator": "exact", "type": "person"}]`.
    properties: Option<String>,
    /// Only with this error, as the list of errors writes it.
    error: Option<String>,
    /// Only where a model asked for this tool.
    tool: Option<String>,
    /// One of the numbers or times of a row. The largest come first.
    sort: Option<String>,
    /// The smallest first.
    #[serde(default)]
    ascending: bool,
    limit: Option<u32>,
    offset: Option<u32>,
}

/// The range, the order and the page of a list. `columns` can be sorted by, and the first of
/// them is the order that is used if none is given.
async fn listed(
    context: &Context,
    access: &TeamAccess,
    filters: ListFilters,
    columns: &[&str],
) -> Result<(Range, String, usize), ApiError> {
    let (limit, offset) = place(filters.limit, filters.offset)?;
    let sort = filters
        .sort
        .as_deref()
        .unwrap_or(columns.first().copied().unwrap_or("key"));
    if !columns.contains(&sort) {
        let text = format!("Must be one of {}.", columns.join(", "));
        return Err(ApiError::invalid("sort", text));
    }
    let order = direction(filters.ascending);
    let tail = format!(
        "ORDER BY {sort} {order}, key LIMIT {} OFFSET {offset}",
        limit + 1
    );
    let filters = Filters {
        date_from: filters.date_from,
        date_to: filters.date_to,
        model: filters.model,
        user: filters.user,
        filter_test_accounts: filters.filter_test_accounts,
        errors: filters.errors,
        properties: filters.properties,
        error: filters.error,
        tool: filters.tool,
    };
    let range = Range::new(context, access, &filters).await?;
    Ok((range, tail, limit as usize))
}

fn cut<T>(mut rows: Vec<T>, limit: usize) -> (Vec<T>, bool) {
    let has_more = rows.len() > limit;
    rows.truncate(limit);
    (rows, has_more)
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct AiUser {
    distinct_id: String,
    traces: u64,
    generations: u64,
    errors: u64,
    /// US dollars.
    cost: f64,
    first_seen: String,
    last_seen: String,
}

#[derive(Debug, Serialize, ToSchema)]
struct AiUserPage {
    results: Vec<AiUser>,
    has_more: bool,
}

/// People with AI events, the most expensive first.
#[utoipa::path(get, path = "/api/projects/{team_id}/ai/users/", operation_id = "listAiUsers",
    params(("team_id" = i64, Path), ListFilters),
    responses((status = 200, body = AiUserPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn users(
    State(context): State<Context>,
    Path(team): Path<String>,
    filters: Result<Query<ListFilters>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<AiUserPage>, ApiError> {
    let access = access(&context, &headers, &team).await?;
    let columns = [
        "cost",
        "traces",
        "generations",
        "errors",
        "first_seen",
        "last_seen",
    ];
    let (range, tail, limit) = listed(&context, &access, query(filters)?, &columns).await?;
    let sql = format!(
        "SELECT distinct_id, distinct_id AS key, \
             uniqExactIf(ai_trace_id, ai_trace_id != '') AS traces, \
             countIf({CALLS}) AS generations, countIf(ai_is_error) AS errors, \
             sumIf(ifNull(ai_cost, 0), {CALLS}) AS cost, \
             {first} AS first_seen, {last} AS last_seen \
         FROM events FINAL WHERE {condition} GROUP BY distinct_id {tail}",
        first = iso("min(timestamp)"),
        last = iso("max(timestamp)"),
        condition = range.condition(),
    );
    let (results, has_more) = cut(range.rows(&context, sql).await?, limit);
    Ok(Json(AiUserPage { results, has_more }))
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct AiError {
    message: String,
    count: u64,
    traces: u64,
    generations: u64,
    spans: u64,
    embeddings: u64,
    sessions: u64,
    users: u64,
    /// On how many days, in the time zone of the project.
    days: u64,
    first_seen: String,
    last_seen: String,
    /// One trace that has it.
    trace_id: String,
}

#[derive(Debug, Serialize, ToSchema)]
struct AiErrorPage {
    results: Vec<AiError>,
    has_more: bool,
}

/// Errors of AI events, the most frequent first.
#[utoipa::path(get, path = "/api/projects/{team_id}/ai/errors/", operation_id = "listAiErrors",
    params(("team_id" = i64, Path), ListFilters),
    responses((status = 200, body = AiErrorPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn errors(
    State(context): State<Context>,
    Path(team): Path<String>,
    filters: Result<Query<ListFilters>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<AiErrorPage>, ApiError> {
    let access = access(&context, &headers, &team).await?;
    let columns = [
        "count",
        "traces",
        "generations",
        "spans",
        "embeddings",
        "sessions",
        "users",
        "days",
        "first_seen",
        "last_seen",
    ];
    let (range, tail, limit) = listed(&context, &access, query(filters)?, &columns).await?;
    let sql = format!(
        "SELECT {message} AS message, message AS key, count() AS count, \
             uniqExactIf(ai_trace_id, ai_trace_id != '') AS traces, \
             countIf(event = '$ai_generation') AS generations, countIf(event = '$ai_span') AS spans, \
             countIf(event = '$ai_embedding') AS embeddings, \
             uniqExactIf(ai_session_id, ai_session_id != '') AS sessions, \
             uniqExact(distinct_id) AS users, \
             uniqExact(toDate(timestamp, {{timezone:String}})) AS days, \
             {first} AS first_seen, {last} AS last_seen, any(ai_trace_id) AS trace_id \
         FROM events FINAL WHERE {condition} AND ai_is_error GROUP BY message {tail}",
        message = message(),
        first = iso("min(timestamp)"),
        last = iso("max(timestamp)"),
        condition = range.condition(),
    );
    let (results, has_more) = cut(range.rows(&context, sql).await?, limit);
    Ok(Json(AiErrorPage { results, has_more }))
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct AiTool {
    tool: String,
    /// How often a model asked for it.
    calls: u64,
    /// Spans with the name of the tool, and those of them that failed.
    results: u64,
    failures: u64,
    traces: u64,
    users: u64,
    sessions: u64,
    /// Part of the calls where the model asked for no other tool, from 0 to 1.
    alone: f64,
    days: u64,
    first_seen: String,
    last_seen: String,
}

#[derive(Debug, Serialize, ToSchema)]
struct AiToolPage {
    results: Vec<AiTool>,
    has_more: bool,
}

/// Tools that models asked for, the most used first.
#[utoipa::path(get, path = "/api/projects/{team_id}/ai/tools/", operation_id = "listAiTools",
    params(("team_id" = i64, Path), ListFilters),
    responses((status = 200, body = AiToolPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn tools(
    State(context): State<Context>,
    Path(team): Path<String>,
    filters: Result<Query<ListFilters>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<AiToolPage>, ApiError> {
    let access = access(&context, &headers, &team).await?;
    let columns = [
        "calls",
        "results",
        "failures",
        "traces",
        "users",
        "sessions",
        "alone",
        "days",
        "first_seen",
        "last_seen",
    ];
    let (range, tail, limit) = listed(&context, &access, query(filters)?, &columns).await?;
    // The model says which tool it wants, and what ran it is a span of its own.
    let sql = format!(
        "SELECT tool, tool AS key, countIf(is_call) AS calls, countIf(NOT is_call) AS results, \
             countIf(NOT is_call AND failed) AS failures, \
             uniqExactIf(trace, is_call AND trace != '') AS traces, \
             uniqExactIf(person, is_call) AS users, \
             uniqExactIf(session, is_call AND session != '') AS sessions, \
             countIf(is_call AND others = 0) / calls AS alone, \
             uniqExactIf(toDate(at, {{timezone:String}}), is_call) AS days, \
             {first} AS first_seen, {last} AS last_seen \
         FROM (SELECT if(event = '$ai_generation', arrayDistinct({TOOLS}), [{NAME}]) AS names, \
                 arrayJoin(names) AS tool, event = '$ai_generation' AS is_call, \
                 length(names) - 1 AS others, ai_is_error AS failed, ai_trace_id AS trace, \
                 distinct_id AS person, ai_session_id AS session, events.timestamp AS at \
             FROM events FINAL WHERE {condition} AND event IN ('$ai_generation', '$ai_span')) \
         WHERE tool != '' GROUP BY tool HAVING calls > 0 {tail}",
        first = iso("minIf(at, is_call)"),
        last = iso("maxIf(at, is_call)"),
        condition = range.condition(),
    );
    let (results, has_more) = cut(range.rows(&context, sql).await?, limit);
    Ok(Json(AiToolPage { results, has_more }))
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
struct AiToolStep {
    /// Null: `after` is the first tool of the trace.
    before: Option<String>,
    /// Null: `before` is the last tool of the trace.
    after: Option<String>,
    /// How often the one came right after the other.
    count: u64,
    traces: u64,
}

#[derive(Debug, Serialize, ToSchema)]
struct AiToolOrder {
    results: Vec<AiToolStep>,
    has_more: bool,
}

/// Which tool models asked for after which, in traces, the most frequent first. Tools in one
/// answer count in the order in which the model named them. With `tool`, only the steps to it
/// and from it.
#[utoipa::path(get, path = "/api/projects/{team_id}/ai/tools/order/",
    operation_id = "listAiToolOrder", params(("team_id" = i64, Path), ListFilters),
    responses((status = 200, body = AiToolOrder), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn tool_order(
    State(context): State<Context>,
    Path(team): Path<String>,
    filters: Result<Query<ListFilters>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<AiToolOrder>, ApiError> {
    let access = access(&context, &headers, &team).await?;
    let columns = ["count", "traces"];
    let (mut range, tail, limit) = listed(&context, &access, query(filters)?, &columns).await?;
    // The calls of other tools are needed too, to know what was before and after.
    let tool = std::mem::take(&mut range.tool);
    let condition = range.condition();
    range.tool = tool;
    let sql = format!(
        "SELECT nullIf(step.1, '') AS before, nullIf(step.2, '') AS after, \
             concat(step.1, '\n', step.2) AS key, \
             count() AS count, uniqExact(trace) AS traces \
         FROM (SELECT trace, arrayJoin(arrayZip(arrayPushFront(all, ''), arrayPushBack(all, ''))) AS step \
             FROM (SELECT trace, arrayFlatten(arrayMap(call -> call.3, \
                     arraySort(groupArray(10000)((at, uuid, names))))) AS all \
                 FROM (SELECT ai_trace_id AS trace, events.timestamp AS at, uuid, {TOOLS} AS names \
                     FROM events FINAL WHERE {condition} AND event = '$ai_generation' \
                         AND ai_trace_id != '' AND notEmpty(names)) \
                 GROUP BY trace)) \
         WHERE {{tool:String}} = '' OR step.1 = {{tool:String}} OR step.2 = {{tool:String}} \
         GROUP BY step {tail}"
    );
    let (results, has_more) = cut(range.rows(&context, sql).await?, limit);
    Ok(Json(AiToolOrder { results, has_more }))
}

const MAX_PREVIEWS: usize = 200;

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct PreviewFilters {
    /// Ids of traces, as a JSON list of at most 200.
    traces: Option<String>,
    /// Ids of events, as a JSON list, instead of `traces`.
    events: Option<String>,
    /// How many characters of a text to give: 200 if left out, at most 5000.
    length: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[schema(as = TracePreview)]
struct Preview {
    /// Of the trace or the event.
    id: String,
    /// The last thing that a person has said in the first call of the trace, or in this call.
    input: String,
    /// What the last call of the trace has answered, or this call.
    output: String,
}

#[derive(Debug, Serialize, ToSchema)]
struct Previews {
    /// Those without a text are left out.
    results: Vec<Preview>,
}

/// The text of a message, also if it is made of parts or wrapped as `{"message": …}`.
fn said(message: &str) -> String {
    let text = |message: &str| {
        format!(
            "if(JSONType({message}, 'content') = 'Array', \
                 arrayStringConcat(arrayFilter(text -> text != '', \
                     arrayMap(part -> JSONExtractString(part, 'text'), \
                         JSONExtractArrayRaw({message}, 'content'))), ' '), \
                 JSONExtractString({message}, 'content'))"
        )
    };
    let (own, inner) = (
        text(message),
        text(&format!("JSONExtractRaw({message}, 'message')")),
    );
    format!("if({own} != '', {own}, {inner})")
}

/// The start of what was asked and answered, for lists of traces or generations. It is an
/// endpoint of its own, so that the numbers do not wait for the long texts.
#[utoipa::path(get, path = "/api/projects/{team_id}/ai/previews/", operation_id = "listAiPreviews",
    params(("team_id" = i64, Path), PreviewFilters),
    responses((status = 200, body = Previews), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
async fn previews(
    State(context): State<Context>,
    Path(team): Path<String>,
    filters: Result<Query<PreviewFilters>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<Previews>, ApiError> {
    let access = access(&context, &headers, &team).await?;
    let filters = query(filters)?;
    let list = |attr: &'static str, text: &str| -> Result<Vec<String>, ApiError> {
        let wrong = || ApiError::invalid(attr, "Must be a JSON list of at most 200 ids.");
        let ids: Vec<String> = serde_json::from_str(text).map_err(|_| wrong())?;
        if ids.len() > MAX_PREVIEWS {
            return Err(wrong());
        }
        Ok(ids)
    };
    let (ids, of_events) = match (&filters.traces, &filters.events) {
        (Some(traces), None) => (list("traces", traces)?, false),
        (None, Some(events)) => {
            let ids = list("events", events)?;
            if ids.iter().any(|id| id.parse::<Uuid>().is_err()) {
                return Err(ApiError::invalid("events", "Must be ids of events."));
            }
            (ids, true)
        }
        _ => return Err(ApiError::invalid("traces", "Give traces or events.")),
    };
    if ids.is_empty() {
        return Ok(Json(Previews { results: vec![] }));
    }
    let length = filters.length.unwrap_or(200).clamp(1, 5000);
    // First which events to read, from small columns, and then only their texts.
    let which = "team_id = {team:Int64} AND event = '$ai_generation'";
    let (key, chosen) = match of_events {
        true => (
            "toString(uuid)",
            format!("{which} AND uuid IN {{ids:Array(UUID)}}"),
        ),
        false => (
            "ai_trace_id",
            format!(
                "{which} AND p_ai_trace_id IN {{ids:Array(String)}} AND uuid IN ( \
                     SELECT arrayJoin([argMin(uuid, events.timestamp), argMax(uuid, events.timestamp)]) \
                     FROM events WHERE {which} AND p_ai_trace_id IN {{ids:Array(String)}} \
                     GROUP BY ai_trace_id)"
            ),
        ),
    };
    let asked = "arrayLast(one -> JSONExtractString(one, 'role') = 'user', \
        JSONExtractArrayRaw(properties, '$ai_input'))";
    let choices = "if(JSONType(properties, '$ai_output_choices') = 'Object', \
        JSONExtractArrayRaw(properties, '$ai_output_choices', 'choices'), \
        JSONExtractArrayRaw(properties, '$ai_output_choices'))[1]";
    let sql = format!(
        "SELECT id, argMin(asked, at) AS input, argMax(answered, at) AS output FROM ( \
             SELECT {key} AS id, events.timestamp AS at, \
                 substringUTF8(if(JSONType(properties, '$ai_input') = 'String', \
                     JSONExtractString(properties, '$ai_input'), {asked}), 1, {length}) AS asked, \
                 substringUTF8(multiIf(JSONType(properties, '$ai_output_choices') = 'String', \
                     JSONExtractString(properties, '$ai_output_choices'), \
                     JSONType(properties, '$ai_output') = 'String', \
                     JSONExtractString(properties, '$ai_output'), {answered}), 1, {length}) AS answered \
             FROM events WHERE {chosen}) \
         GROUP BY id HAVING input != '' OR output != ''",
        asked = said(asked),
        answered = said(choices),
    );
    let statement = statement(&context, sql)
        .param("team", access.team.id.0)
        .param_array("ids", &ids);
    let results = rows(statement).await?;
    Ok(Json(Previews { results }))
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
