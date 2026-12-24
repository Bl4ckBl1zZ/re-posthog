//! `/tracing/spans/...`

use std::collections::HashMap;

use app_core::json::Room;
use serde::Serialize;

use super::*;
use crate::filters::hex;

const MAX_TRACES: u64 = 1000;
const SPANS_PER_PAGE: u64 = 2000;

#[derive(Serialize, ToSchema)]
pub(crate) struct SpansPage {
    /// Spans with `trace_id`, `span_id`, `name`, `duration_nano` and others.
    #[schema(value_type = Vec<Object>)]
    results: Vec<Value>,
    #[serde(rename = "hasMore")]
    has_more: bool,
    #[serde(rename = "nextCursor")]
    next_cursor: Option<String>,
}

/// The columns of a span, and `more`.
fn columns(query: &Value, more: &str) -> String {
    let with = |column: &str| match query["excludeAttributes"] == true {
        true => format!("CAST(map() AS Map(String, String)) AS {column}"),
        false => column.to_owned(),
    };
    format!(
        "uuid, trace_id, span_id, parent_span_id, name, kind, service_name, status_code, \
         status_message, timestamp, end_time, duration_nano, is_root_span, {}, {}, {more}",
        with("attributes"),
        with("resource_attributes"),
    )
}

/// These are JSON in the table.
fn open_json(rows: &mut [Value]) {
    let mut room = Room::default();
    for row in rows {
        for name in ["events", "links"] {
            let text = row[name].as_str();
            if text.is_some_and(|text| !room.takes(text)) {
                row[name] = json!([]);
                row[format!("{name}_too_large_to_show")] = true.into();
                continue;
            }
            if let Some(value) = text.map(|text| serde_json::from_str(text).unwrap_or_default()) {
                row[name] = value;
            }
        }
    }
}

/// Finds traces, or with `flatSpans` single spans. For each trace it gives its root and up
/// to `prefetchSpans` more spans.
#[utoipa::path(post, path = "/api/projects/{team_id}/tracing/spans/query",
    operation_id = "querySpans", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = SpansPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn query(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<SpansPage>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    let query = search(sent)?;
    let limit = limit(&query, 100, MAX_TRACES)?;
    let offset = query["offset"].as_u64().unwrap_or(0).min(1_000_000);
    let range = range(&team, &query)?;
    let by_duration = query["orderBy"] == "duration";
    let (order, sign) = match query["orderDirection"] == "ASC" {
        true => ("ASC", ">"),
        false => ("DESC", "<"),
    };
    let after = query["after"].as_str().filter(|_| !by_duration);
    let is_flat = query["flatSpans"] == true;
    let filter = Filter::new(&context, &team, Table::Spans, &query, None).await?;
    let page = if is_flat {
        let mut filter = filter;
        filter.time(range);
        if let Some(cursor) = after {
            let (time, id) = read_cursor(cursor, "span_id")?;
            let (time, id) = (filter.params.time(time), filter.params.text(id));
            filter.push(format!(
                "timestamp {sign}= {time} AND (timestamp, span_id) {sign} ({time}, {id})"
            ));
        }
        let more = "timestamp AS trace_start, duration_nano AS trace_duration, 1 AS matched_filter";
        let sql = format!(
            "SELECT {} FROM trace_spans WHERE {} ORDER BY {} {order}, span_id {order} \
             LIMIT {} OFFSET {offset}",
            columns(&query, more),
            filter.sql(),
            if by_duration {
                "duration_nano"
            } else {
                "timestamp"
            },
            limit + 1,
        );
        let mut results: Vec<Value> = rows(&context, sql, filter.params).await?;
        let has_more = results.len() as u64 > limit;
        results.truncate(limit as usize);
        let last = results.last().filter(|_| has_more && !by_duration);
        let next_cursor =
            last.map(|row| write_cursor(&row["timestamp"], "span_id", &row["span_id"]));
        SpansPage {
            results,
            has_more,
            next_cursor,
        }
    } else {
        let mut traces = filter.clone();
        traces.time(range);
        if query["rootSpans"] != false {
            traces.push("is_root_span".into());
        }
        let mut having = String::new();
        if let Some(cursor) = after {
            let (time, id) = read_cursor(cursor, "trace_id")?;
            let (time, id) = (traces.params.time(time), traces.params.text(id));
            having = format!("HAVING (trace_start, trace_id) {sign} ({time}, {id})");
        }
        // Lengths from the clocks of the clients, which have nanoseconds, for a single span.
        let sql = format!(
            "SELECT trace_id, min(timestamp) AS trace_start, greatest(max(duration_nano), \
             toUInt64(dateDiff('microsecond', min(timestamp), max(end_time))) * 1000) \
             AS trace_duration FROM trace_spans WHERE {} GROUP BY trace_id {having} \
             ORDER BY {} {order}, trace_id {order} LIMIT {} OFFSET {offset}",
            traces.sql(),
            if by_duration {
                "trace_duration"
            } else {
                "trace_start"
            },
            limit + 1,
        );
        let mut found: Vec<Value> = rows(&context, sql, traces.params).await?;
        let has_more = found.len() as u64 > limit;
        found.truncate(limit as usize);
        let last = found.last().filter(|_| has_more && !by_duration);
        let next_cursor =
            last.map(|row| write_cursor(&row["trace_start"], "trace_id", &row["trace_id"]));
        let prefetch = query["prefetchSpans"].as_u64().unwrap_or(1).clamp(1, 100);
        SpansPage {
            results: spans_of(&context, &team, &query, filter, found, prefetch).await?,
            has_more,
            next_cursor,
        }
    };
    Ok(Json(page))
}

/// The first spans of each of the traces, in the order of the traces.
async fn spans_of(
    context: &Context,
    team: &Team,
    query: &Value,
    mut matched: Filter,
    traces: Vec<Value>,
    per_trace: u64,
) -> Result<Vec<Value>, ApiError> {
    let time = |trace: &Value| DateTime::parse_from_rfc3339(trace["trace_start"].as_str()?).ok();
    let times = || traces.iter().filter_map(time).map(|time| time.to_utc());
    let (Some(first), Some(last)) = (times().min(), times().max()) else {
        return Ok(vec![]);
    };
    // Other spans of a trace can be a little earlier than the one that was found.
    let day = chrono::TimeDelta::days(1);
    let near = Range {
        from: first - day / 24,
        to: last + day,
    };
    let matches = format!("({}) AS matched_filter", matched.sql());
    let ids = traces.iter().filter_map(|trace| trace["trace_id"].as_str());
    let ids = matched.params.list(ids.map(str::to_owned).collect());
    let mut filter = Filter {
        params: matched.params,
        ..Filter::team(team.id)
    };
    filter.push("expires_at > now()".into());
    filter.push(format!("trace_id IN {ids}"));
    filter.time(near);
    let more = format!(
        "{matches}, count() OVER (PARTITION BY trace_id) AS trace_span_count, \
         countIf(status_code = 2) OVER (PARTITION BY trace_id) AS trace_error_count"
    );
    let sql = format!(
        "SELECT {} FROM trace_spans WHERE {} \
         ORDER BY is_root_span DESC, matched_filter DESC, timestamp, span_id \
         LIMIT {per_trace} BY trace_id",
        columns(query, &more),
        filter.sql()
    );
    let spans: Vec<Value> = rows(context, sql, filter.params).await?;
    let mut by_trace: HashMap<String, Vec<Value>> = HashMap::new();
    for span in spans {
        let id = span["trace_id"].as_str().unwrap_or_default().to_owned();
        by_trace.entry(id).or_default().push(span);
    }
    let mut results = vec![];
    for trace in traces {
        let id = trace["trace_id"].as_str().unwrap_or_default();
        for mut span in by_trace.remove(id).unwrap_or_default() {
            for name in ["trace_start", "trace_duration"] {
                span[name] = trace[name].clone();
            }
            results.push(span);
        }
    }
    Ok(results)
}

#[derive(Default, Deserialize, ToSchema)]
#[serde(default)]
pub(crate) struct WhichSpans {
    /// All that is kept, if this is missing.
    #[serde(rename = "dateRange")]
    #[schema(value_type = Object)]
    date_range: Value,
    #[serde(rename = "excludeAttributes")]
    exclude_attributes: bool,
    offset: u64,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct TracePage {
    /// Spans, the earliest first, also with `events`, `links` and `self_time_nano`.
    #[schema(value_type = Vec<Object>)]
    results: Vec<Value>,
    #[serde(rename = "hasMore")]
    has_more: bool,
    #[serde(rename = "nextOffset")]
    next_offset: Option<u64>,
}

/// All spans of a trace, 2,000 at a time.
#[utoipa::path(post, path = "/api/projects/{team_id}/tracing/spans/trace/{trace_id}",
    operation_id = "getTrace",
    params(("team_id" = i64, Path), ("trace_id" = String, Path, description = "32 hex digits")),
    request_body = WhichSpans,
    responses((status = 200, body = TracePage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn trace(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team, trace)): Path<(String, String)>,
    sent: Body<WhichSpans>,
) -> Result<Json<TracePage>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    let which = body(sent)?;
    let mut filter = Filter::team(team.id);
    let id = filter.params.text(hex(&trace));
    filter.push(format!("trace_id = {id} AND expires_at > now()"));
    if which.date_range.is_object() {
        let range = range(&team, &json!({"dateRange": which.date_range}))?;
        filter.time(range);
    }
    let query = json!({"excludeAttributes": which.exclude_attributes});
    let more = match which.exclude_attributes {
        true => "instrumentation_scope",
        false => "events, links, instrumentation_scope",
    };
    let sql = format!(
        "SELECT {}, 1 AS matched_filter, timestamp AS trace_start, duration_nano AS trace_duration \
         FROM trace_spans WHERE {} ORDER BY timestamp, is_root_span DESC, span_id, uuid \
         LIMIT {} OFFSET {}",
        columns(&query, more),
        filter.sql(),
        SPANS_PER_PAGE + 1,
        which.offset.min(1_000_000),
    );
    let mut results: Vec<Value> = rows(&context, sql, filter.params).await?;
    let has_more = results.len() as u64 > SPANS_PER_PAGE;
    results.truncate(SPANS_PER_PAGE as usize);
    open_json(&mut results);
    self_times(&mut results);
    Ok(Json(TracePage {
        results,
        has_more,
        next_offset: has_more.then(|| which.offset + SPANS_PER_PAGE),
    }))
}

/// Time of each span in which none of its children on this page ran.
pub(super) fn self_times(spans: &mut [Value]) {
    let range = |span: &Value| {
        let start = DateTime::parse_from_rfc3339(span["timestamp"].as_str()?).ok()?;
        let start = start.timestamp_nanos_opt()?;
        // Programs send any number as the length.
        let length = span["duration_nano"].as_i64()?.max(0);
        Some((start, start.saturating_add(length)))
    };
    let mut children: HashMap<String, Vec<(i64, i64)>> = HashMap::new();
    for span in spans.iter() {
        if let (Some(parent), Some(range)) = (span["parent_span_id"].as_str(), range(span)) {
            children.entry(parent.to_owned()).or_default().push(range);
        }
    }
    for span in spans {
        let Some((start, end)) = range(span) else {
            continue;
        };
        let mut busy = 0;
        let mut until = start;
        let id = span["span_id"].as_str().unwrap_or_default();
        if let Some(ranges) = children.get_mut(id) {
            ranges.sort_unstable();
            for &(from, to) in ranges.iter() {
                let (from, to) = (from.max(until), to.min(end));
                if to > from {
                    busy += to - from;
                    until = to;
                }
            }
        }
        span["self_time_nano"] = (end - start - busy).into();
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct Bars {
    #[schema(value_type = Vec<Object>)]
    results: Vec<Value>,
}

/// Traces, or spans with `"rootSpans": false`, over time, by service.
#[utoipa::path(post, path = "/api/projects/{team_id}/tracing/spans/sparkline",
    operation_id = "getSpansSparkline", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = Bars), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn sparkline(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<Bars>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    let query = search(sent)?;
    let range = range(&team, &query)?;
    let filter = Filter::new(&context, &team, Table::Spans, &query, None).await?;
    let count = match query["rootSpans"] != false {
        true => "uniqExactIf(trace_id, is_root_span)",
        false => "count()",
    };
    let by = match query["sparklineBreakdownBy"] == "status" {
        true => ("if(status_code = 2, 'error', 'ok')", "status"),
        false => ("service_name", "service"),
    };
    let results = chart(&context, Table::Spans, filter, range, by, (count, false)).await?;
    Ok(Json(Bars { results }))
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SpanCount {
    count: u64,
    /// Traces whose root span matches.
    #[serde(rename = "traceCount")]
    trace_count: u64,
}

#[utoipa::path(post, path = "/api/projects/{team_id}/tracing/spans/count",
    operation_id = "countSpans", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = SpanCount), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn count(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<SpanCount>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    let query = search(sent)?;
    let range = range(&team, &query)?;
    let filter = Filter::new(&context, &team, Table::Spans, &query, None).await?;
    // With `"rootSpans": false` also traces where only another span fits.
    let traces = match query["rootSpans"] != false {
        true => "uniqExactIf(trace_id, is_root_span)",
        false => "uniq(trace_id)",
    };
    let count = count_rows(&context, Table::Spans, filter.clone(), range, "count()").await?;
    let trace_count = count_rows(&context, Table::Spans, filter, range, traces).await?;
    Ok(Json(SpanCount { count, trace_count }))
}

/// Buckets of durations are 1, 2, 5, 10, 20, 50 and so on, as PostHog's. This is the 1, 10, 100.
const DECADE: &str = "toUInt64(round(exp10(floor(log10(greatest(duration_nano, 1))))))";
const BUCKET: &str =
    "decade * multiIf(duration_nano < 2 * decade, 1, duration_nano < 5 * decade, 2, 5)";

/// How many spans took how long. Each bucket is about twice as long as the one before.
#[utoipa::path(post, path = "/api/projects/{team_id}/tracing/spans/duration-histogram",
    operation_id = "getSpanDurations", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = Bars), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn duration_histogram(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<Bars>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    let query = search(sent)?;
    let range = range(&team, &query)?;
    let mut filter = Filter::new(&context, &team, Table::Spans, &query, None).await?;
    filter.time(range);
    if query["rootSpans"] != false {
        filter.push("is_root_span".into());
    }
    let sql = format!(
        "WITH {DECADE} AS decade SELECT {BUCKET} AS bucket_ns, service_name AS service, \
         count() AS count FROM trace_spans WHERE {} GROUP BY bucket_ns, service \
         ORDER BY bucket_ns, count DESC LIMIT 10 BY bucket_ns LIMIT 10000",
        filter.sql()
    );
    let results = rows(&context, sql, filter.params).await?;
    Ok(Json(Bars { results }))
}

#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct HeatmapCell {
    /// Start in seconds since 1970.
    time: i64,
    /// Least duration of its spans. The next one begins at 2, 5 or 10 times its first digit.
    bucket_ns: u64,
    count: u64,
    error_count: u64,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct Heatmap {
    /// Seconds from one time to the next.
    step: i64,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    results: Vec<HeatmapCell>,
}

/// How many spans took how long, over time.
#[utoipa::path(post, path = "/api/projects/{team_id}/tracing/spans/latency-heatmap",
    operation_id = "getSpanLatencyHeatmap", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = Heatmap), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn latency_heatmap(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<Heatmap>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    let query = search(sent)?;
    let range = range(&team, &query)?;
    let step = step(range);
    let mut filter = Filter::new(&context, &team, Table::Spans, &query, None).await?;
    filter.time(range);
    if query["rootSpans"] != false {
        filter.push("is_root_span".into());
    }
    let sql = format!(
        "WITH {DECADE} AS decade \
         SELECT intDiv(toUnixTimestamp(timestamp), {step}) * {step} AS time, \
         {BUCKET} AS bucket_ns, count() AS count, countIf(status_code = 2) AS error_count \
         FROM trace_spans WHERE {} GROUP BY time, bucket_ns ORDER BY time, bucket_ns LIMIT 20000",
        filter.sql()
    );
    let results = rows(&context, sql, filter.params).await?;
    Ok(Json(Heatmap {
        step,
        from: range.from,
        to: range.to,
        results,
    }))
}

#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct Operation {
    service_name: String,
    name: String,
    count: u64,
    error_count: u64,
    p50_duration_nano: f64,
    p95_duration_nano: f64,
    p99_duration_nano: f64,
    p999_duration_nano: f64,
    /// Together, also where they ran at the same time.
    total_duration_nano: u64,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct Operations {
    results: Vec<Operation>,
    /// Length of the time that was looked at, for rates.
    seconds: i64,
    /// Whether there are more than were given.
    #[serde(rename = "hasMore")]
    has_more: bool,
}

/// Spans by service and name: how many, how many failed, and how long they took. Those with the
/// largest total time come first.
#[utoipa::path(post, path = "/api/projects/{team_id}/tracing/spans/operations",
    operation_id = "listSpanOperations", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = Operations), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn operations(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<Operations>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    let query = search(sent)?;
    let limit = limit(&query, 500, 1000)?;
    let range = range(&team, &query)?;
    let mut filter = Filter::new(&context, &team, Table::Spans, &query, None).await?;
    filter.time(range);
    // A t-digest is small, whatever the number of spans.
    let sql = format!(
        "SELECT service_name, name, count, error_count, quantiles[1] AS p50_duration_nano, \
         quantiles[2] AS p95_duration_nano, quantiles[3] AS p99_duration_nano, \
         quantiles[4] AS p999_duration_nano, total_duration_nano FROM (\
         SELECT toString(service_name) AS service_name, name, count() AS count, \
         countIf(status_code = 2) AS error_count, \
         arrayMap(one -> toFloat64(one), \
         quantilesTDigest(0.5, 0.95, 0.99, 0.999)(duration_nano)) AS quantiles, \
         sum(duration_nano) AS total_duration_nano FROM trace_spans WHERE {} \
         GROUP BY service_name, name ORDER BY total_duration_nano DESC, service_name, name \
         LIMIT {})",
        filter.sql(),
        limit + 1,
    );
    let mut results: Vec<Operation> = rows(&context, sql, filter.params).await?;
    results.sort_by(|a, b| b.total_duration_nano.cmp(&a.total_duration_nano));
    let has_more = results.len() as u64 > limit;
    results.truncate(limit as usize);
    Ok(Json(Operations {
        results,
        seconds: (range.to - range.from).num_seconds().max(1),
        has_more,
    }))
}

#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct ServiceName {
    name: String,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct ServiceNames {
    results: Vec<ServiceName>,
}

#[utoipa::path(get, path = "/api/projects/{team_id}/tracing/spans/service-names",
    operation_id = "listSpanServices", params(("team_id" = i64, Path), Suggest),
    responses((status = 200, body = ServiceNames), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn service_names(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    Query(suggest): Query<Suggest>,
) -> Result<Json<ServiceNames>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    let suggest = Suggest {
        attribute_type: Some("resource".into()),
        ..suggest
    };
    let mut filter = suggest.filter(&team, Table::Spans)?;
    let search = suggest.search.as_deref().unwrap_or_default();
    let pattern = filter.params.text(format!("%{}%", like(search)));
    let sql = format!(
        "SELECT DISTINCT toString(service_name) AS name FROM log_attributes \
         WHERE {} AND name != '' AND lower(name) LIKE {pattern} ORDER BY name LIMIT 1000",
        filter.sql()
    );
    let results = rows(&context, sql, filter.params).await?;
    Ok(Json(ServiceNames { results }))
}

/// Names of attributes, for filters.
#[utoipa::path(get, path = "/api/projects/{team_id}/tracing/spans/attributes",
    operation_id = "listSpanAttributes", params(("team_id" = i64, Path), Suggest),
    responses((status = 200, body = AttributeNames), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn attributes(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    Query(suggest): Query<Suggest>,
) -> Result<Json<AttributeNames>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    names(&context, &team, Table::Spans, suggest).await
}

/// Values of one attribute, for filters.
#[utoipa::path(get, path = "/api/projects/{team_id}/tracing/spans/values",
    operation_id = "listSpanAttributeValues", params(("team_id" = i64, Path), Suggest),
    responses((status = 200, body = AttributeValues), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn values(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    Query(suggest): Query<Suggest>,
) -> Result<Json<AttributeValues>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    values_of(&context, &team, Table::Spans, suggest).await
}

#[derive(Serialize, ToSchema)]
pub(crate) struct HasSpans {
    #[serde(rename = "hasSpans")]
    has_spans: bool,
}

#[utoipa::path(get, path = "/api/projects/{team_id}/tracing/spans/has_spans",
    operation_id = "hasSpans", params(("team_id" = i64, Path)),
    responses((status = 200, body = HasSpans), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub(crate) async fn has_spans(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
) -> Result<Json<HasSpans>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    let has_spans = has_any(&context, &team, Table::Spans).await?;
    Ok(Json(HasSpans { has_spans }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_span_without_end() {
        let span = |id: &str, parent: &str, length: i64| {
            json!({"span_id": id, "parent_span_id": parent, "duration_nano": length,
                "timestamp": "2026-01-01T00:00:00Z"})
        };
        let mut spans = [span("a", "", i64::MAX), span("b", "a", 1000)];
        self_times(&mut spans);
        let start = 1_767_225_600_000_000_000;
        assert_eq!(spans[0]["self_time_nano"], i64::MAX - start - 1000);
        assert_eq!(spans[1]["self_time_nano"], 1000);
    }

    #[test]
    fn events_of_spans_without_room_are_named() {
        let small = r#"[{"name":"a"}]"#;
        let large = format!("[{}]", vec![r#"{"":1}"#; 200_000].join(","));
        let mut rows = [
            json!({"events": large, "links": "[]"}),
            json!({"events": small, "links": small}),
        ];
        open_json(&mut rows);
        let expected = json!([
            {"events": [], "events_too_large_to_show": true, "links": []},
            {"events": [{"name": "a"}], "links": [{"name": "a"}]},
        ]);
        assert_eq!(json!(rows), expected);
    }
}
