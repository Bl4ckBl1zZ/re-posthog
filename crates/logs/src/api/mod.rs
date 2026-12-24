//! The API, in PostHog's shapes: `docs/compat` has nothing about it, their code is in
//! `products/logs` and `products/tracing`.

use std::collections::BTreeMap;
use std::time::Duration;

use app_core::clickhouse;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use app_core::json::weight;
use app_core::teams::Team;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{MethodRouter, get, post};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::Semaphore;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::filters::{Filter, Params, Range, Table, like, range, strings};
use crate::settings::{self, ChangeLogsSettings, LogsSettings};
use app_core::auth::{Level, Scope, TeamAccess};

mod anomalies;
mod around;
mod logs;
mod rules;
mod simulate;
mod summaries;
mod traces;
mod views;

/// PostHog's paths end in a slash. Both forms work, ours are documented.
pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new()
        .routes(routes!(logs::query))
        .routes(routes!(logs::sparkline))
        .routes(routes!(logs::count))
        .routes(routes!(logs::alert_query))
        .routes(routes!(logs::patterns))
        .routes(routes!(logs::group_by))
        .routes(routes!(simulate::simulate))
        .routes(routes!(rules::list, rules::create))
        .routes(routes!(rules::reorder))
        .routes(routes!(rules::read, rules::change, rules::delete))
        .routes(routes!(logs::facet_values))
        .routes(routes!(logs::attributes))
        .routes(routes!(logs::values))
        .routes(routes!(logs::has_logs))
        .routes(routes!(read_settings, change_settings))
        .routes(routes!(views::list_logs, views::create_logs))
        .routes(routes!(
            views::read_logs,
            views::change_logs,
            views::delete_logs
        ))
        .routes(routes!(traces::query))
        .routes(routes!(traces::trace))
        .routes(routes!(traces::sparkline))
        .routes(routes!(traces::count))
        .routes(routes!(traces::duration_histogram))
        .routes(routes!(traces::latency_heatmap))
        .routes(routes!(traces::operations))
        .routes(routes!(traces::service_names))
        .routes(routes!(traces::attributes))
        .routes(routes!(traces::values))
        .routes(routes!(traces::has_spans))
        .routes(routes!(summaries::log_services))
        .routes(routes!(summaries::count_ranges))
        .routes(routes!(summaries::group_logs))
        .routes(routes!(summaries::impact))
        .routes(routes!(summaries::patterns_diff))
        .routes(routes!(around::context))
        .routes(routes!(anomalies::scan))
        .routes(routes!(anomalies::series_bands))
        .routes(routes!(summaries::service_health))
        .routes(routes!(summaries::aggregate))
        .routes(routes!(summaries::attribute_breakdown))
        .routes(routes!(summaries::tree))
        .routes(routes!(views::list_tracing, views::create_tracing))
        .routes(routes!(
            views::read_tracing,
            views::change_tracing,
            views::delete_tracing
        ));
    let slashes: [(&str, MethodRouter<Context>); 42] = [
        ("logs/query/", post(logs::query)),
        ("logs/sparkline/", post(logs::sparkline)),
        ("logs/count/", post(logs::count)),
        ("logs/alert_query/", post(logs::alert_query)),
        ("logs/patterns/", post(logs::patterns)),
        ("logs/group_by/", post(logs::group_by)),
        ("logs/simulate_alert/", post(simulate::simulate)),
        ("logs/sampling_rules/", get(rules::list).post(rules::create)),
        ("logs/sampling_rules/reorder/", post(rules::reorder)),
        (
            "logs/sampling_rules/{id}/",
            get(rules::read).patch(rules::change).delete(rules::delete),
        ),
        ("logs/facet_values/", post(logs::facet_values)),
        ("logs/attributes/", get(logs::attributes)),
        ("logs/values/", get(logs::values)),
        ("logs/has_logs/", get(logs::has_logs)),
        ("logs/settings/", get(read_settings).patch(change_settings)),
        (
            "logs/views/",
            get(views::list_logs).post(views::create_logs),
        ),
        (
            "logs/views/{short_id}/",
            get(views::read_logs)
                .patch(views::change_logs)
                .delete(views::delete_logs),
        ),
        ("tracing/spans/query/", post(traces::query)),
        ("tracing/spans/trace/{trace_id}/", post(traces::trace)),
        ("tracing/spans/sparkline/", post(traces::sparkline)),
        ("tracing/spans/count/", post(traces::count)),
        (
            "tracing/spans/duration-histogram/",
            post(traces::duration_histogram),
        ),
        (
            "tracing/spans/latency-heatmap/",
            post(traces::latency_heatmap),
        ),
        ("tracing/spans/operations/", post(traces::operations)),
        ("tracing/spans/service-names/", get(traces::service_names)),
        ("tracing/spans/attributes/", get(traces::attributes)),
        ("tracing/spans/values/", get(traces::values)),
        ("tracing/spans/has_spans/", get(traces::has_spans)),
        ("logs/services/", post(summaries::log_services)),
        ("logs/count-ranges/", post(summaries::count_ranges)),
        ("logs/group-by/", post(summaries::group_logs)),
        ("logs/impact/", post(summaries::impact)),
        ("logs/patterns_diff/", post(summaries::patterns_diff)),
        ("logs/context/", post(around::context)),
        ("logs/anomalies/scan/", post(anomalies::scan)),
        (
            "logs/anomalies/series_bands/",
            post(anomalies::series_bands),
        ),
        (
            "tracing/spans/service_health/",
            post(summaries::service_health),
        ),
        ("tracing/spans/aggregate/", post(summaries::aggregate)),
        (
            "tracing/spans/attribute-breakdown/",
            post(summaries::attribute_breakdown),
        ),
        ("tracing/spans/tree/", post(summaries::tree)),
        (
            "tracing/views/",
            get(views::list_tracing).post(views::create_tracing),
        ),
        (
            "tracing/views/{short_id}/",
            get(views::read_tracing)
                .patch(views::change_tracing)
                .delete(views::delete_tracing),
        ),
    ];
    for (path, methods) in slashes {
        router = router.route(&format!("/api/projects/{{team_id}}/{path}"), methods);
    }
    router.layer(axum::middleware::from_fn(app_core::http::weigh_json))
}

const LOGS: Scope = Scope::read("logs");
const TRACING: Scope = Scope::read("tracing");

async fn access(
    context: &Context,
    headers: &HeaderMap,
    team: &str,
    scope: Scope,
) -> Result<TeamAccess, ApiError> {
    let team = team.parse().map(TeamId).map_err(|_| ApiError::NotFound)?;
    context.auth.team(headers, team, scope).await
}

async fn open(
    context: &Context,
    headers: &HeaderMap,
    team: &str,
    scope: Scope,
) -> Result<Arc<Team>, ApiError> {
    Ok(access(context, headers, team, scope).await?.team)
}

type Body<T> = Result<Json<T>, JsonRejection>;

fn body<T>(body: Body<T>) -> Result<T, ApiError> {
    let invalid = |error: JsonRejection| ApiError::Invalid {
        code: "invalid_input",
        detail: error.body_text(),
        attr: None,
    };
    body.map(|Json(body)| body).map_err(invalid)
}

/// What the endpoints for searching take.
#[derive(Deserialize, ToSchema)]
pub(crate) struct Search {
    /// Filters as in PostHog: `dateRange`, `serviceNames`, `filterGroup` and others.
    #[schema(value_type = Object)]
    #[serde(default)]
    query: Value,
}

fn search(sent: Body<Search>) -> Result<Value, ApiError> {
    match body(sent)?.query {
        Value::Null => Ok(json!({})),
        query @ Value::Object(_) => Ok(query),
        _ => Err(ApiError::invalid("query", "query must be an object")),
    }
}

/// Queries that run at the same time, for all projects. Others wait.
static ROOM: Semaphore = Semaphore::const_new(6);
const TIME: Duration = Duration::from_secs(30);
const MEMORY: u64 = 1024 * 1024 * 1024;
const ANSWER: u64 = 64 * 1024 * 1024;
/// Of an answer as values. Usual ones have three times their text, but attributes can be small
/// and many.
const WEIGHT: usize = 192 << 20;

const TOO_MUCH: &str = "This searches too much. Choose a shorter time or more filters.";

fn invalid_input(detail: &str) -> ApiError {
    ApiError::Invalid {
        code: "invalid_input",
        detail: detail.into(),
        attr: None,
    }
}

/// Runs a query of a user, with limits.
async fn rows<T: serde::de::DeserializeOwned>(
    context: &Context,
    sql: String,
    params: Params,
) -> Result<Vec<T>, ApiError> {
    let _turn = tokio::time::timeout(TIME, ROOM.acquire())
        .await
        .map_err(|_| ApiError::Unavailable("Too many searches are running. Try again.".into()))?;
    let statement = context
        .clickhouse_read
        .statement(sql + "\nFORMAT JSONEachRow")
        .setting("date_time_output_format", "iso")
        .setting("output_format_json_quote_64bit_integers", 0)
        // Or `attributes` in a condition would be the one that is shown, which can be empty.
        .setting("prefer_column_name_to_alias", 1)
        .setting("max_memory_usage", MEMORY)
        .setting("max_bytes_before_external_sort", MEMORY / 4)
        .setting("max_bytes_before_external_group_by", MEMORY / 4)
        .setting("max_threads", 2)
        .timeout(TIME)
        .max_answer(ANSWER);
    let body = params.apply(statement).execute().await.map_err(explain)?;
    let text = std::str::from_utf8(&body).map_err(ApiError::internal)?;
    if weight(text) > WEIGHT {
        return Err(invalid_input(TOO_MUCH));
    }
    let lines = text.lines().filter(|line| !line.is_empty());
    let rows = lines.map(|line| serde_json::from_str(line).map_err(ApiError::internal));
    rows.collect()
}

fn explain(error: clickhouse::Error) -> ApiError {
    match &error {
        // Time, memory, rows, bytes, size of the answer.
        clickhouse::Error::Rejected {
            code: 158 | 159 | 160 | 241 | 307 | 396,
            ..
        } => invalid_input(TOO_MUCH),
        clickhouse::Error::Rejected { code: 427, .. } => {
            invalid_input("The regular expression is not valid.")
        }
        clickhouse::Error::TooLarge => invalid_input("The filters are too long."),
        error if error.is_temporary() => {
            ApiError::Unavailable("The database is busy. Try again.".into())
        }
        _ => ApiError::internal(error),
    }
}

/// The length of the bars of a chart in seconds, so that there are about 50.
fn step(range: Range) -> i64 {
    const STEPS: [i64; 15] = [
        1, 5, 10, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14_400, 21_600, 43_200, 86_400,
    ];
    let wanted = (range.to - range.from).num_seconds() / 50;
    let near = STEPS.iter().min_by_key(|step| (*step - wanted).abs());
    near.copied().unwrap_or(86_400)
}

const OTHER: &str = "$$_posthog_breakdown_other_$$";
const SERIES: usize = 10;

#[derive(Deserialize)]
struct Bar {
    time: i64,
    part: String,
    count: u64,
    bytes: u64,
}

/// Bars with their parts in time order. Each time is there, also without anything in it.
/// The largest parts keep their name, the others become one.
fn bars(range: Range, step: i64, found: Vec<Bar>, name: &str, by_bytes: bool) -> Vec<Value> {
    let mut totals: BTreeMap<&str, u64> = BTreeMap::new();
    for bar in &found {
        *totals.entry(&bar.part).or_default() += if by_bytes { bar.bytes } else { bar.count };
    }
    let mut order: Vec<_> = totals.into_iter().collect();
    order.sort_by_key(|&(part, total)| (std::cmp::Reverse(total), part));
    let kept: Vec<&str> = order.iter().take(SERIES).map(|(part, _)| *part).collect();
    let mut times: BTreeMap<i64, BTreeMap<&str, (u64, u64)>> = BTreeMap::new();
    let first = range.from.timestamp().div_euclid(step);
    let last = (range.to.timestamp_micros() - 1)
        .div_euclid(step * 1_000_000)
        .max(first);
    for index in (first..=last).take(5000) {
        times.insert(index * step, BTreeMap::new());
    }
    for bar in &found {
        let part = if kept.contains(&bar.part.as_str()) {
            &bar.part
        } else {
            OTHER
        };
        let sums = times.entry(bar.time).or_default().entry(part).or_default();
        sums.0 += bar.count;
        sums.1 += bar.bytes;
    }
    let mut rows = vec![];
    for (time, mut parts) in times {
        if parts.is_empty() {
            parts.insert("", (0, 0));
        }
        let time = DateTime::from_timestamp(time, 0)
            .unwrap_or_default()
            .to_rfc3339();
        for (part, (count, bytes)) in parts {
            let part = if part.is_empty() { "(no value)" } else { part };
            let mut row = json!({"time": time, name: part, "count": count});
            if by_bytes {
                row["bytes_uncompressed"] = bytes.into();
            }
            rows.push(row);
        }
    }
    rows
}

/// Counts for a chart, by a column.
async fn chart(
    context: &Context,
    table: Table,
    mut filter: Filter,
    range: Range,
    (column, name): (&str, &str),
    (count, by_bytes): (&str, bool),
) -> Result<Vec<Value>, ApiError> {
    let step = step(range);
    filter.time(range);
    let sql = format!(
        "SELECT intDiv(toUnixTimestamp(timestamp), {step}) * {step} AS time, \
         toString({column}) AS part, {count} AS count, {} AS bytes FROM {} WHERE {} \
         GROUP BY time, part LIMIT 200000",
        if by_bytes {
            "sum(bytes)"
        } else {
            "toUInt64(0)"
        },
        table.name(),
        filter.sql(),
    );
    let found = rows(context, sql, filter.params).await?;
    Ok(bars(range, step, found, name, by_bytes))
}

#[derive(Deserialize)]
struct Count {
    count: u64,
}

async fn count_rows(
    context: &Context,
    table: Table,
    mut filter: Filter,
    range: Range,
    count: &str,
) -> Result<u64, ApiError> {
    filter.time(range);
    let sql = format!(
        "SELECT {count} AS count FROM {} WHERE {}",
        table.name(),
        filter.sql()
    );
    let rows: Vec<Count> = rows(context, sql, filter.params).await?;
    Ok(rows.first().map_or(0, |row| row.count))
}

async fn has_any(context: &Context, team: &Team, table: Table) -> Result<bool, ApiError> {
    let sql = format!(
        "SELECT 1 AS count FROM {} WHERE team_id = {} LIMIT 1",
        table.name(),
        team.id
    );
    Ok(!rows::<Count>(context, sql, Params::default())
        .await?
        .is_empty())
}

/// PostHog sends lists and ranges as JSON in the address.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Suggest {
    /// Part of the name.
    search: Option<String>,
    /// Name of the attribute, for its values.
    key: Option<String>,
    /// Part of the value.
    value: Option<String>,
    /// Only these names, with commas.
    keys: Option<String>,
    /// `log` or `resource`.
    attribute_type: Option<String>,
    /// JSON with `date_from` and `date_to`.
    #[serde(rename = "dateRange")]
    date_range: Option<String>,
    date_from: Option<String>,
    date_to: Option<String>,
    /// JSON list.
    #[serde(rename = "serviceNames")]
    service_names: Option<String>,
    limit: Option<String>,
    offset: Option<String>,
}

impl Suggest {
    fn is_resource(&self) -> bool {
        let kind = self.attribute_type.as_deref().unwrap_or_default();
        matches!(
            kind,
            "resource" | "span_resource" | "span_resource_attribute"
        )
    }

    /// Where to look: hours, services and the kind of attribute.
    fn filter(&self, team: &Team, table: Table) -> Result<Filter, ApiError> {
        let json = |text: &Option<String>| -> Value {
            let text = text.as_deref().unwrap_or("null");
            serde_json::from_str(text).unwrap_or_default()
        };
        let mut dates = json(&self.date_range);
        if !dates.is_object() {
            dates = json!({"date_from": self.date_from, "date_to": self.date_to});
        }
        let range = range(team, &json!({"dateRange": dates}))?;
        let kind = match (table, self.is_resource()) {
            (Table::Logs, false) => "log",
            (Table::Logs, true) => "resource",
            (Table::Spans, false) => "span",
            (Table::Spans, true) => "span_resource",
        };
        let mut filter = Filter::team(team.id);
        filter.push(format!("attribute_type = '{kind}'"));
        filter.push(format!(
            "hour >= toDateTime({}, 'UTC') AND hour <= toDateTime({}, 'UTC')",
            range.from.timestamp().clamp(0, i64::from(u32::MAX)) / 3600 * 3600,
            range.to.timestamp().clamp(0, i64::from(u32::MAX))
        ));
        let services = strings(&json(&self.service_names), "serviceNames")?;
        if !services.is_empty() {
            let services = filter.params.list(services);
            filter.push(format!("has({services}, toString(service_name))"));
        }
        Ok(filter)
    }

    fn page(&self) -> (u32, u32) {
        let number = |text: &Option<String>| text.as_deref().and_then(|text| text.parse().ok());
        (
            number(&self.limit).unwrap_or(100).clamp(1, 1000),
            number(&self.offset).unwrap_or(0),
        )
    }
}

#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct AttributeName {
    name: String,
    /// `log_attribute`, `log_resource_attribute`, `span_attribute` or
    /// `span_resource_attribute`.
    #[serde(rename = "propertyFilterType", default)]
    filter_type: String,
    #[serde(rename = "matchedOn", default)]
    matched_on: String,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct AttributeNames {
    results: Vec<AttributeName>,
    count: u64,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct AttributeValue {
    id: String,
    name: String,
    count: u64,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct AttributeValues {
    results: Vec<AttributeValue>,
    refreshing: bool,
}

async fn names(
    context: &Context,
    team: &Team,
    table: Table,
    suggest: Suggest,
) -> Result<Json<AttributeNames>, ApiError> {
    let mut filter = suggest.filter(team, table)?;
    let search = suggest.search.as_deref().unwrap_or_default();
    let pattern = filter.params.text(format!("%{}%", like(search)));
    filter.push(format!("lower(attribute_key) LIKE {pattern}"));
    if let Some(keys) = suggest.keys.as_deref().filter(|keys| !keys.is_empty()) {
        let keys = keys.split(',').map(|key| key.trim().to_owned()).collect();
        let keys = filter.params.list(keys);
        filter.push(format!("has({keys}, toString(attribute_key))"));
    }
    let exact = filter.params.text(search.to_ascii_lowercase());
    let (limit, offset) = suggest.page();
    let sql = format!(
        "SELECT toString(attribute_key) AS name FROM log_attributes WHERE {} GROUP BY name \
         ORDER BY lower(name) = {exact} DESC, sum(attribute_count) DESC, name \
         LIMIT {limit} OFFSET {offset}",
        filter.sql()
    );
    let mut results: Vec<AttributeName> = rows(context, sql, filter.params).await?;
    let kind = match (table, suggest.is_resource()) {
        (Table::Logs, false) => "log_attribute",
        (Table::Logs, true) => "log_resource_attribute",
        (Table::Spans, false) => "span_attribute",
        (Table::Spans, true) => "span_resource_attribute",
    };
    for result in &mut results {
        result.filter_type = kind.into();
        result.matched_on = "key".into();
    }
    let count = u64::from(offset) + results.len() as u64;
    Ok(Json(AttributeNames { results, count }))
}

async fn values_of(
    context: &Context,
    team: &Team,
    table: Table,
    suggest: Suggest,
) -> Result<Json<AttributeValues>, ApiError> {
    let key = suggest.key.as_deref().filter(|key| !key.is_empty());
    let key = key.ok_or_else(|| ApiError::invalid("key", "key is required"))?;
    let mut filter = suggest.filter(team, table)?;
    let key = filter.params.text(key);
    filter.push(format!("attribute_key = {key} AND attribute_value != ''"));
    let search = suggest.value.as_deref().unwrap_or_default();
    let pattern = filter.params.text(format!("%{}%", like(search)));
    filter.push(format!("lower(attribute_value) LIKE {pattern}"));
    let exact = filter.params.text(search.to_ascii_lowercase());
    let (limit, offset) = suggest.page();
    let sql = format!(
        "SELECT attribute_value AS id, attribute_value AS name, sum(attribute_count) AS count \
         FROM log_attributes WHERE {} GROUP BY attribute_value \
         ORDER BY lower(attribute_value) = {exact} DESC, count DESC, attribute_value \
         LIMIT {limit} OFFSET {offset}",
        filter.sql()
    );
    let results = rows(context, sql, filter.params).await?;
    let refreshing = false;
    Ok(Json(AttributeValues {
        results,
        refreshing,
    }))
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SettingsAnswer {
    #[serde(flatten)]
    settings: LogsSettings,
    /// Bytes that arrived today, UTC. Missing if it cannot be found out now.
    used_today_bytes: Option<u64>,
}

async fn with_usage(context: &Context, team: &Team, settings: LogsSettings) -> SettingsAnswer {
    let used = settings::used_today(context, team.id).await;
    SettingsAnswer {
        settings,
        used_today_bytes: used.ok(),
    }
}

/// How long logs and traces are kept, their daily limit, and the attributes that link them
/// to persons and sessions.
#[utoipa::path(get, path = "/api/projects/{team_id}/logs/settings",
    operation_id = "getLogsSettings", params(("team_id" = i64, Path)),
    responses((status = 200, body = SettingsAnswer), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub(crate) async fn read_settings(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
) -> Result<Json<SettingsAnswer>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    let settings = settings::read(&context, &team).await?;
    Ok(Json(with_usage(&context, &team, settings).await))
}

/// Only for admins of the project.
#[utoipa::path(patch, path = "/api/projects/{team_id}/logs/settings",
    operation_id = "changeLogsSettings", params(("team_id" = i64, Path)),
    request_body = ChangeLogsSettings,
    responses((status = 200, body = SettingsAnswer), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn change_settings(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    change: Body<ChangeLogsSettings>,
) -> Result<Json<SettingsAnswer>, ApiError> {
    let access = access(&context, &headers, &team, Scope::write("logs")).await?;
    if access.level < Level::Admin {
        return Err(ApiError::Forbidden);
    }
    let settings = settings::change(&context, &access.team, body(change)?).await?;
    Ok(Json(with_usage(&context, &access.team, settings).await))
}

/// The place after the last row of a page: base64 of JSON, as in PostHog.
fn write_cursor(time: &Value, name: &str, id: &Value) -> String {
    use base64::Engine as _;
    let cursor = json!({"timestamp": time, name: id}).to_string();
    base64::prelude::BASE64_STANDARD.encode(cursor)
}

fn read_cursor(cursor: &str, name: &str) -> Result<(DateTime<Utc>, String), ApiError> {
    use base64::Engine as _;
    let read = || {
        let cursor = base64::prelude::BASE64_STANDARD.decode(cursor).ok()?;
        let cursor: Value = serde_json::from_slice(&cursor).ok()?;
        let time = DateTime::parse_from_rfc3339(cursor["timestamp"].as_str()?).ok()?;
        Some((time.to_utc(), cursor[name].as_str()?.to_owned()))
    };
    read().ok_or_else(|| ApiError::invalid("after", "Invalid cursor format"))
}

fn limit(query: &Value, default: u64, max: u64) -> Result<u64, ApiError> {
    match &query["limit"] {
        Value::Null => Ok(default),
        value => value
            .as_u64()
            .filter(|limit| *limit > 0)
            .map(|limit| limit.min(max))
            .ok_or_else(|| ApiError::invalid("limit", "This must be a number above 0.")),
    }
}
