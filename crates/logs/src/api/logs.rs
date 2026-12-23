//! `/logs/...`

use serde::Serialize;
use uuid::Uuid;

use super::*;
use crate::filters::Facet;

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
    if query["customColumns"]
        .as_array()
        .is_some_and(|columns| !columns.is_empty())
    {
        return Err(ApiError::invalid(
            "customColumns",
            "Custom columns are not supported.",
        ));
    }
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
    let with = |column: &str| match query["excludeAttributes"] == true {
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
    for row in &mut results {
        row["live_logs_checkpoint"] = checkpoint.clone();
    }
    Ok(Json(LogsPage {
        query,
        results,
        has_more,
        next_cursor,
        max_exportable: MAX_LOGS,
        columns: None,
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
