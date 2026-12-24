//! `/logs/...`

use app_core::json::{Room, too_large};
use serde::Serialize;
use uuid::Uuid;

use super::*;
use crate::filters::Facet;
use crate::rows::fields;

const MAX_LOGS: u64 = 2000;

#[derive(Serialize, ToSchema)]
pub(crate) struct LogsPage {
    /// The query as it was understood.
    #[schema(value_type = Object)]
    query: Value,
    /// Logs with `uuid`, `timestamp`, `body`, `severity_text`, `attributes` and others.
    #[schema(value_type = Vec<Object>)]
    results: Vec<Value>,
    #[serde(rename = "hasMore")]
    has_more: bool,
    #[serde(rename = "nextCursor")]
    next_cursor: Option<String>,
    #[serde(rename = "maxExportableLogs")]
    max_exportable: u64,
    columns: Option<Vec<String>>,
}

/// Finds logs. For a live view, send `liveLogsCheckpoint` of the last answer back: then only
/// what has arrived since then is searched. Some logs can come twice, with the same `uuid`.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/query", operation_id = "queryLogs",
    params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = LogsPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn query(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<LogsPage>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    let query = search(sent)?;
    let custom = custom_columns(&query["customColumns"])?;
    let limit = limit(&query, 1000, MAX_LOGS)?;
    let range = range(&team, &query)?;
    let is_earliest = query["orderBy"] == "earliest";
    let mut filter = Filter::new(&context, &team, Table::Logs, &query, None).await?;
    filter.time(range);
    if let Some(checkpoint) = query["liveLogsCheckpoint"].as_str() {
        let time = DateTime::parse_from_rfc3339(checkpoint).map_err(|_| {
            ApiError::invalid("liveLogsCheckpoint", "Invalid liveLogsCheckpoint format")
        })?;
        let time = filter.params.time(time.to_utc());
        filter.push(format!("observed_timestamp >= {time}"));
    }
    if let Some(cursor) = query["after"].as_str() {
        let (time, id) = read_cursor(cursor, "uuid")?;
        let id = Uuid::parse_str(&id);
        let id = id.map_err(|_| ApiError::invalid("after", "Invalid cursor format"))?;
        let (time, id) = (filter.params.time(time), filter.params.uuid(id));
        let sign = if is_earliest { ">" } else { "<" };
        // The first condition finds the place in the index.
        filter.push(format!(
            "timestamp {sign}= {time} AND (timestamp, uuid) {sign} ({time}, {id})"
        ));
    }
    let checkpoint = checkpoint(&context, &team).await?;
    let with = |column: &str| match query["excludeAttributes"] == true && custom.is_empty() {
        true => format!("CAST(map() AS Map(String, String)) AS {column}"),
        false => column.to_owned(),
    };
    let order = if is_earliest { "ASC" } else { "DESC" };
    // The inner query reads whole rows only for the page.
    let sql = format!(
        "SELECT uuid, trace_id, span_id, body, {}, timestamp, observed_timestamp, \
         severity_text, severity_number, severity_text AS level, {}, \
         toString(resource_fingerprint) AS resource_fingerprint, instrumentation_scope, \
         event_name, service_name FROM logs WHERE {} \
         ORDER BY timestamp {order}, uuid {order} LIMIT {}",
        with("attributes"),
        with("resource_attributes"),
        filter.sql(),
        limit + 1,
    );
    let mut results: Vec<Value> = rows(&context, sql, filter.params).await?;
    let has_more = results.len() as u64 > limit;
    results.truncate(limit as usize);
    let last = results.last().filter(|_| has_more);
    let next_cursor = last.map(|row| write_cursor(&row["timestamp"], "uuid", &row["uuid"]));
    let mut room = Room::default();
    for row in &mut results {
        row["live_logs_checkpoint"] = checkpoint.clone();
        for column in &custom {
            row[&column.name] = column.of(row, &mut room);
        }
    }
    Ok(Json(LogsPage {
        query,
        results,
        has_more,
        next_cursor,
        max_exportable: MAX_LOGS,
        columns: (!custom.is_empty()).then(|| custom.into_iter().map(|one| one.name).collect()),
    }))
}

/// Everything that arrived before this is stored. Uploads that arrive together can be
/// stored in another order, so there is some room.
async fn checkpoint(context: &Context, team: &Team) -> Result<Value, ApiError> {
    let sql = format!(
        "SELECT max(observed_timestamp) - toIntervalSecond(3) AS time, count() AS count FROM logs \
         WHERE team_id = {} AND timestamp >= now() - toIntervalDay(1) \
         AND observed_timestamp >= now() - toIntervalDay(1)",
        team.id
    );
    let rows: Vec<Value> = rows(context, sql, Params::default()).await?;
    let row = rows.into_iter().next().filter(|row| row["count"] != 0);
    Ok(row.map_or(Value::Null, |mut row| row["time"].take()))
}

/// The number of logs over time, by severity or service.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/sparkline",
    operation_id = "getLogsSparkline", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = Vec<Object>), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn sparkline(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<Vec<Value>>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    let query = search(sent)?;
    let range = range(&team, &query)?;
    let filter = Filter::new(&context, &team, Table::Logs, &query, None).await?;
    let by = match query["sparklineBreakdownBy"] == "service" {
        true => ("service_name", "service"),
        false => ("severity_text", "severity"),
    };
    let by_bytes = query["sparklineRankBy"] == "bytes";
    let bars = chart(
        &context,
        Table::Logs,
        filter,
        range,
        by,
        ("count()", by_bytes),
    );
    Ok(Json(bars.await?))
}

#[derive(Serialize, ToSchema)]
pub(crate) struct LogCount {
    count: u64,
}

#[utoipa::path(post, path = "/api/projects/{team_id}/logs/count", operation_id = "countLogs",
    params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = LogCount), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn count(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<LogCount>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    let query = search(sent)?;
    let range = range(&team, &query)?;
    let filter = Filter::new(&context, &team, Table::Logs, &query, None).await?;
    let count = count_rows(&context, Table::Logs, filter, range, "count()").await?;
    Ok(Json(LogCount { count }))
}

#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct FacetValue {
    value: String,
    count: u64,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct FacetValues {
    results: Vec<FacetValue>,
}

/// The values of a field and how many logs have them, with all filters except its own.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/facet_values",
    operation_id = "getLogsFacetValues", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = FacetValues), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn facet_values(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<FacetValues>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    let query = search(sent)?;
    let given = |name: &str| query[name].as_str().filter(|name| !name.is_empty());
    let facet = match (
        given("facetField"),
        given("facetAttribute"),
        given("facetResourceAttribute"),
    ) {
        (Some("severity_text"), None, None) => Facet::Column("severity_text"),
        (Some("service_name"), None, None) => Facet::Column("service_name"),
        (None, Some(key), None) => Facet::Attribute(key.into()),
        (None, None, Some(key)) => Facet::Resource(key.into()),
        _ => {
            let detail = "Provide exactly one of facetField (severity_text or service_name), \
                facetResourceAttribute or facetAttribute";
            return Err(ApiError::invalid("facetField", detail));
        }
    };
    let range = range(&team, &query)?;
    let mut filter = Filter::new(&context, &team, Table::Logs, &query, Some(&facet)).await?;
    filter.time(range);
    let column = match &facet {
        Facet::Column(column) => (*column).to_owned(),
        Facet::Attribute(key) => format!("attributes[{}]", filter.params.text(key)),
        Facet::Resource(key) => format!("resource_attributes[{}]", filter.params.text(key)),
    };
    if let Some(search) = given("facetSearch") {
        let pattern = filter.params.text(format!("%{}%", like(search)));
        filter.push(format!("lower({column}) LIKE {pattern}"));
    }
    let sql = format!(
        "SELECT toString({column}) AS value, count() AS count FROM logs WHERE {} \
         GROUP BY value HAVING value != '' ORDER BY count DESC, value LIMIT 100",
        filter.sql()
    );
    let results = rows(&context, sql, filter.params).await?;
    Ok(Json(FacetValues { results }))
}

/// Names of attributes, for filters.
#[utoipa::path(get, path = "/api/projects/{team_id}/logs/attributes",
    operation_id = "listLogAttributes", params(("team_id" = i64, Path), Suggest),
    responses((status = 200, body = AttributeNames), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn attributes(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    Query(suggest): Query<Suggest>,
) -> Result<Json<AttributeNames>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    names(&context, &team, Table::Logs, suggest).await
}

/// Values of one attribute, for filters.
#[utoipa::path(get, path = "/api/projects/{team_id}/logs/values",
    operation_id = "listLogAttributeValues", params(("team_id" = i64, Path), Suggest),
    responses((status = 200, body = AttributeValues), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn values(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    Query(suggest): Query<Suggest>,
) -> Result<Json<AttributeValues>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    values_of(&context, &team, Table::Logs, suggest).await
}

#[derive(Serialize, ToSchema)]
pub(crate) struct HasLogs {
    #[serde(rename = "hasLogs")]
    has_logs: bool,
}

#[utoipa::path(get, path = "/api/projects/{team_id}/logs/has_logs", operation_id = "hasLogs",
    params(("team_id" = i64, Path)),
    responses((status = 200, body = HasLogs), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub(crate) async fn has_logs(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
) -> Result<Json<HasLogs>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    let has_logs = has_any(&context, &team, Table::Logs).await?;
    Ok(Json(HasLogs { has_logs }))
}

#[derive(Serialize, ToSchema)]
pub(crate) struct AlertQuery {
    /// SQL for an insight, with one row and one column.
    query: String,
}

/// Turns a filter into a query for an alert: how many logs match in the last
/// `windowMinutes`, 5 if not given. `dateRange` does not count. With `periods` above 1 it gives
/// how many of the last checks, `everyMinutes` apart, were `operator` (`above` or `below`)
/// `threshold`, and 0 if the latest one was not.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/alert_query",
    operation_id = "getLogsAlertQuery", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = AlertQuery), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn alert_query(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<AlertQuery>, ApiError> {
    open(&context, &headers, &team, LOGS).await?;
    let query = search(sent)?;
    let minutes = match &query["windowMinutes"] {
        Value::Null => Some(5),
        minutes => minutes
            .as_u64()
            .filter(|minutes| (1..=1440).contains(minutes)),
    };
    let minutes = minutes.and_then(|minutes| u32::try_from(minutes).ok());
    let minutes = minutes
        .ok_or_else(|| ApiError::invalid("windowMinutes", "This must be from 1 to 1440."))?;
    let number = |name: &'static str, default: u64, max: u64| {
        let value = match &query[name] {
            Value::Null => Some(default),
            value => value.as_u64().filter(|number| (1..=max).contains(number)),
        };
        let value = value.and_then(|number| u32::try_from(number).ok());
        value.ok_or_else(|| ApiError::invalid(name, format!("This must be from 1 to {max}.")))
    };
    let count = number("periods", 1, 10)?;
    let every = number("everyMinutes", 2, 1440)?;
    let query = if count == 1 {
        crate::hogql::count(&query, minutes)?
    } else {
        let limit = query["threshold"].as_i64().filter(|limit| *limit >= 0);
        let limit = limit.ok_or_else(|| {
            ApiError::invalid("threshold", "This must be a number that is not negative.")
        })?;
        let checks = crate::hogql::Checks {
            minutes,
            every,
            count,
            is_above: query["operator"] != "below",
            limit,
        };
        crate::hogql::bad_checks(&query, &checks)?
    };
    Ok(Json(AlertQuery { query }))
}

/// A column that was asked for by the name of an attribute.
struct Custom {
    name: String,
    source: String,
    path: String,
}

impl Custom {
    fn of(&self, row: &Value, room: &mut Room) -> Value {
        if self.source != "body" {
            return row[&self.source][&self.path].clone();
        }
        let body = row["body"].as_str().unwrap_or_default();
        let mut parts = self.path.split('.');
        let found = parts.try_fold(body, |json, part| Some(fields(json, [part])?[0]?.get()));
        match found {
            Some(json) if room.takes(json) => serde_json::from_str(json).unwrap_or_default(),
            Some(_) => too_large(),
            None => Value::Null,
        }
    }
}

/// PostHog takes any expression here. That is what the SQL editor is for.
fn custom_columns(value: &Value) -> Result<Vec<Custom>, ApiError> {
    const MAX: usize = 50;
    let names = strings(value, "customColumns")?;
    let wrong = |detail: &str| ApiError::invalid("customColumns", detail);
    if names.len() > MAX {
        return Err(wrong("These are too many columns."));
    }
    let columns = names.into_iter().map(|name| {
        let parts = name.split_once('.').filter(|(source, path)| {
            matches!(*source, "attributes" | "resource_attributes" | "body") && !path.is_empty()
        });
        let (source, path) = parts.ok_or_else(|| {
            wrong("Use `attributes.<name>`, `resource_attributes.<name>` or `body.<path>`.")
        })?;
        let (source, path) = (source.to_owned(), path.to_owned());
        Ok(Custom { name, source, path })
    });
    columns.collect()
}

#[derive(Serialize, ToSchema)]
pub(crate) struct PatternsAnswer {
    /// The most frequent first.
    patterns: Vec<crate::patterns::Pattern>,
    /// How many logs were looked at.
    scanned_count: usize,
    total_count: u64,
    /// Whether that is only a part, so that the counts are estimates.
    sampled: bool,
    /// Logs of the other time, if two are compared.
    baseline_total_count: Option<u64>,
}

/// What patterns are made of.
struct Sample {
    lines: Vec<crate::patterns::Line>,
    total: u64,
    is_part: bool,
}

/// Some logs of a time, and how many there are.
async fn sample(context: &Context, mut filter: Filter, range: Range) -> Result<Sample, ApiError> {
    /// As many as PostHog looks at.
    const SAMPLE: u64 = 10_000;
    let all = filter.clone();
    let total = count_rows(context, Table::Logs, all, range, "count()").await?;
    filter.time(range);
    let is_part = total > SAMPLE;
    if is_part {
        // By the id, so that the same question gives the same answer.
        let part = total.div_ceil(SAMPLE);
        filter.push(format!("cityHash64(uuid) % {part} = 0"));
    }
    let sql = format!(
        "SELECT substringUTF8(body, 1, {}) AS body, toString(severity_text) AS severity_text, \
         toString(service_name) AS service_name, timestamp FROM logs WHERE {} LIMIT {}",
        crate::patterns::MAX_TEXT,
        filter.sql(),
        SAMPLE * 2,
    );
    Ok(Sample {
        lines: rows(context, sql, filter.params).await?,
        total,
        is_part,
    })
}

/// Groups logs that say the same with other numbers, ids and times in them. With
/// `compareDateRange`, a range like `dateRange`, each pattern also has its count at that time.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/patterns",
    operation_id = "getLogsPatterns", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = PatternsAnswer), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn patterns(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<PatternsAnswer>, ApiError> {
    const SHOWN: usize = 200;
    let team = open(&context, &headers, &team, LOGS).await?;
    let query = search(sent)?;
    let now = range(&team, &query)?;
    let before = match &query["compareDateRange"] {
        Value::Null => None,
        other => Some(range(&team, &json!({"dateRange": other}))?),
    };
    let filter = Filter::new(&context, &team, Table::Logs, &query, None).await?;
    let old = match before {
        Some(before) => Some((sample(&context, filter.clone(), before).await?, before)),
        None => None,
    };
    let new = sample(&context, filter, now).await?;
    let scanned_count = new.lines.len();
    let total_count = new.total;
    let sampled = new.is_part || old.as_ref().is_some_and(|(old, _)| old.is_part);
    let baseline_total_count = old.as_ref().map(|(old, _)| old.total);
    let work = move || {
        let find = |sample: Sample, range: Range, limit: usize| {
            crate::patterns::find(sample.lines, sample.total, limit, (range.from, range.to))
        };
        match old {
            None => find(new, now, SHOWN),
            // Cut only when both are there: one that is rare now can have been frequent.
            Some((old, before)) => {
                let old = find(old, before, usize::MAX);
                crate::patterns::compare(find(new, now, usize::MAX), old, SHOWN)
            }
        }
    };
    let patterns = tokio::task::spawn_blocking(work).await;
    Ok(Json(PatternsAnswer {
        patterns: patterns.map_err(ApiError::internal)?,
        scanned_count,
        total_count,
        sampled,
        baseline_total_count,
    }))
}

#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct LogGroup {
    /// One for each of the keys, in their order. Empty where a log does not have it.
    values: Vec<String>,
    log_count: u64,
    /// With severity error or fatal.
    error_count: u64,
    last_seen: String,
    #[serde(skip_serializing, default)]
    groups: u64,
    #[serde(skip_serializing, default)]
    logs: u64,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct LogGroups {
    results: Vec<LogGroup>,
    /// Also those that are not in `results`.
    group_count: u64,
    log_count: u64,
}

/// Counts logs by one to three keys: `groupBys` is a list of `{"type", "key"}` as in
/// `filterGroup`. `orderBy` is `log_count`, `error_count` or `last_seen`, `orderDirection`
/// `ASC` or `DESC`.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/group_by",
    operation_id = "groupLogs", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = LogGroups), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn group_by(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<LogGroups>, ApiError> {
    const MAX_KEYS: usize = 3;
    let team = open(&context, &headers, &team, LOGS).await?;
    let query = search(sent)?;
    let limit = limit(&query, 100, 500)?;
    let range = range(&team, &query)?;
    let wrong = |detail: &str| ApiError::invalid("groupBys", detail);
    let keys = query["groupBys"].as_array();
    let keys = keys.filter(|keys| (1..=MAX_KEYS).contains(&keys.len()));
    let keys = keys.ok_or_else(|| wrong("Group by one to three keys."))?;
    let order = match query["orderBy"].as_str() {
        None | Some("log_count") => "log_count",
        Some("error_count") => "error_count",
        Some("last_seen") => "last_seen",
        _ => return Err(ApiError::invalid("orderBy", "This is not an order.")),
    };
    let direction = match query["orderDirection"] == "ASC" {
        true => "ASC",
        false => "DESC",
    };
    let mut filter = Filter::new(&context, &team, Table::Logs, &query, None).await?;
    filter.time(range);
    let mut columns = vec![];
    for one in keys {
        let key = one["key"].as_str().unwrap_or_default();
        let column = match (one["type"].as_str().unwrap_or_default(), key) {
            ("log", "severity_text" | "severity_level" | "level") => "severity_text".to_owned(),
            ("log", "service_name" | "event_name" | "trace_id" | "span_id") => key.to_owned(),
            ("log_attribute", key) if !key.is_empty() => {
                format!("attributes[{}]", filter.params.text(key))
            }
            ("log_resource_attribute", key) if !key.is_empty() => {
                format!("resource_attributes[{}]", filter.params.text(key))
            }
            _ => return Err(wrong("Logs cannot be grouped by this.")),
        };
        // Long texts as keys would fill the memory.
        columns.push(format!("substringUTF8(toString({column}), 1, 500)"));
    }
    let sql = format!(
        "SELECT [{}] AS `values`, count() AS log_count, \
         countIf(severity_text IN ('error', 'fatal')) AS error_count, \
         max(timestamp) AS last_seen, count() OVER () AS groups, sum(count()) OVER () AS logs \
         FROM logs WHERE {} GROUP BY `values` \
         ORDER BY {order} {direction}, `values` LIMIT {limit}",
        columns.join(", "),
        filter.sql()
    );
    let results: Vec<LogGroup> = rows(&context, sql, filter.params).await?;
    let first = results.first();
    let (group_count, log_count) = first.map_or((0, 0), |first| (first.groups, first.logs));
    Ok(Json(LogGroups {
        results,
        group_count,
        log_count,
    }))
}
