//! What the player shows next to a recording: events and console messages.

use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::READ;
use super::recordings::{check_exists, recordings_by_id};

const MAX_PAGE: u32 = 5000;
/// Characters of an address or a text that are shown.
const SHOWN: usize = 2000;
const DAY_MS: i64 = 24 * 3600 * 1000;

fn check_limit(limit: Option<u32>) -> Result<u32, ApiError> {
    let limit = limit.unwrap_or(MAX_PAGE);
    if (1..=MAX_PAGE).contains(&limit) {
        return Ok(limit);
    }
    Err(ApiError::invalid("limit", format!("Use 1 to {MAX_PAGE}.")))
}

/// A cursor is a time and what comes after it in the order.
fn read_after<T: std::str::FromStr>(after: Option<&str>) -> Result<Option<(i64, T)>, ApiError> {
    let read = |after: &str| {
        let (time, id) = after.split_once(':')?;
        Some((time.parse().ok()?, id.parse().ok()?))
    };
    let invalid = || ApiError::invalid("after", "Use `next` of the page before.");
    after
        .map(|after| read(after).ok_or_else(invalid))
        .transpose()
}

fn query<T>(query: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    let query = query.map_err(|error| ApiError::Invalid {
        code: "invalid_input",
        detail: error.body_text(),
        attr: None,
    });
    query.map(|Query(query)| query)
}

/// An event that the SDK sent in the same session.
#[derive(Serialize, ToSchema)]
pub struct SessionEvent {
    uuid: Uuid,
    event: String,
    timestamp: DateTime<Utc>,
    distinct_id: String,
    /// The page, or the screen of an app.
    url: String,
    /// The text of what was pressed, or the message of an error.
    text: String,
    /// The value of the property that sums up this event best. The project chooses it with the
    /// definition of the event. Empty without one.
    primary: String,
}

/// Events of the libraries, whose main property is known. The same as in the pages of
/// definitions, but without `$exception`: its message, which is in `text`, says more.
const PRIMARY: [(&str, &str); 15] = [
    ("$pageview", "$pathname"),
    ("$pageleave", "$pathname"),
    ("$screen", "$screen_name"),
    ("$feature_flag_called", "$feature_flag"),
    ("$experiment_exposure", "$feature_flag"),
    ("$ai_generation", "$ai_model"),
    ("$ai_evaluation", "$ai_evaluation_name"),
    ("$ai_metric", "$ai_metric_name"),
    ("$ai_trace", "$ai_span_name"),
    ("$ai_span", "$ai_span_name"),
    ("$csp_violation", "$csp_violated_directive"),
    ("Deep link opened", "url"),
    ("$mcp_tool_call", "$mcp_tool_name"),
    ("$mcp_resource_read", "$mcp_resource_name"),
    ("$mcp_prompt_get", "$mcp_resource_name"),
];
/// They go along in the address of the query.
const MAX_CHOSEN: i64 = 500;

/// Names of events and their main properties, as two lists in the same order.
async fn primary_properties(
    context: &Context,
    team: TeamId,
) -> Result<(Vec<String>, Vec<String>), ApiError> {
    let known = PRIMARY.iter();
    let known = known.map(|(event, property)| ((*event).to_owned(), (*property).to_owned()));
    let (mut names, mut properties): (Vec<String>, Vec<String>) = known.unzip();
    // Those of the libraries cannot be changed.
    let chosen: Vec<(String, String)> = sqlx::query_as(
        "SELECT d.name, d.primary_property FROM event_definitions d \
         JOIN teams t ON t.project_id = d.project_id \
         WHERE t.id = $1 AND d.primary_property <> '' AND d.name <> ALL ($2) \
         ORDER BY d.last_seen_at DESC NULLS LAST LIMIT $3",
    )
    .bind(team)
    .bind(&names)
    .bind(MAX_CHOSEN)
    .fetch_all(&context.postgres)
    .await?;
    for (name, property) in chosen {
        names.push(name);
        properties.push(property);
    }
    Ok((names, properties))
}

#[derive(Serialize, ToSchema)]
pub struct SessionEventList {
    /// From the first to the last.
    results: Vec<SessionEvent>,
    /// Pass it as `after` for the next page.
    next: Option<String>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct EventPage {
    /// 1 to 5,000, which is also the default.
    limit: Option<u32>,
    /// `next` of the page before.
    after: Option<String>,
}

/// The events of the session of a recording, up to a day before and after it.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/{session_id}/events",
    operation_id = "listRecordingEvents", tag = "session_recordings",
    params(("team_id" = i64, Path), ("session_id" = String, Path), EventPage),
    responses((status = 200, body = SessionEventList), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn events(
    State(context): State<Context>,
    Path((team, session_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
    page: Result<Query<EventPage>, QueryRejection>,
) -> Result<Json<SessionEventList>, ApiError> {
    #[derive(Deserialize)]
    struct Row {
        id: Uuid,
        name: String,
        time_ms: i64,
        distinct: String,
        url: String,
        text: String,
        main: String,
    }
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    let page = query(page)?;
    let limit = check_limit(page.limit)?;
    let after: Option<(i64, Uuid)> = read_after(page.after.as_deref())?;
    super::check_id(&session_id)?;
    let found = recordings_by_id(&context, team, std::slice::from_ref(&session_id)).await?;
    let recording = found.first().ok_or(ApiError::NotFound)?;
    let condition = if after.is_some() {
        "HAVING (time_ms, id) > ({after:Int64}, {after_id:UUID}) "
    } else {
        ""
    };
    let from = recording.start_time.timestamp_millis() - DAY_MS;
    let to = recording.end_time.timestamp_millis() + DAY_MS;
    // Anybody can send long texts. A page can have fewer events than asked for, as `next` tells.
    let first = |one: &str, other: &str| {
        let text = |name: &str| format!("JSONExtractString(properties, '{name}')");
        let text = format!("coalesce(nullIf({}, ''), {})", text(one), text(other));
        format!(
            "any(if(lengthUTF8({text}) > {SHOWN}, \
             concat(substringUTF8({text}, 1, {SHOWN}), ' …'), {text}))"
        )
    };
    let url = first("$current_url", "$screen_name");
    let text = first("$el_text", "$exception_message");
    let (names, properties) = primary_properties(&context, team).await?;
    let key = "transform(toString(event), {primary_events:Array(String)}, \
               {primary_keys:Array(String)}, '')";
    // A list or a number is shown as it is written.
    let main = format!(
        "multiIf(JSONType(properties, {key}) = 'String', JSONExtractString(properties, {key}), \
         JSONType(properties, {key}) = 'Null', '', JSONExtractRaw(properties, {key}))"
    );
    let main = format!(
        "any(if(lengthUTF8({main}) > {SHOWN}, \
         concat(substringUTF8({main}, 1, {SHOWN}), ' …'), {main}))"
    );
    let mut limit = limit;
    let mut rows: Vec<Row> = loop {
        // The same event can be in the table more than once.
        let statement = context.clickhouse_read.statement(format!(
            "SELECT uuid AS id, toUnixTimestamp64Milli(any(timestamp)) AS time_ms, \
             any(toString(event)) AS name, any(distinct_id) AS distinct, \
             {url} AS url, {text} AS text, {main} AS main \
             FROM events WHERE team_id = {{team:Int64}} AND session_id = {{session:String}} \
             AND timestamp >= fromUnixTimestamp64Milli({{from:Int64}}, 'UTC') \
             AND timestamp <= fromUnixTimestamp64Milli({{to:Int64}}, 'UTC') \
             GROUP BY uuid {condition}ORDER BY time_ms, id LIMIT {}",
            limit + 1
        ));
        let mut statement = statement
            .param("team", team)
            .param("session", &session_id)
            .param("from", from)
            .param("to", to)
            .setting("output_format_json_quote_64bit_integers", 0);
        statement = statement
            .param_array("primary_events", &names)
            .param_array("primary_keys", &properties);
        if let Some((time, id)) = after {
            statement = statement.param("after", time).param("after_id", id);
        }
        match super::rows(statement).await {
            Err(ApiError::Invalid {
                code: super::TOO_LARGE,
                ..
            }) if limit > 1 => limit = (limit / 4).max(1),
            rows => break rows?,
        }
    };
    let has_more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let last = rows.last().filter(|_| has_more);
    let next = last.map(|row| format!("{}:{}", row.time_ms, row.id));
    let results = rows.into_iter().map(|row| SessionEvent {
        uuid: row.id,
        event: row.name,
        timestamp: DateTime::from_timestamp_millis(row.time_ms).unwrap_or_default(),
        distinct_id: row.distinct,
        url: row.url,
        text: row.text,
        primary: row.main,
    });
    let results = results.collect();
    Ok(Json(SessionEventList { results, next }))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

impl LogLevel {
    fn name(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct ConsoleMessage {
    timestamp: DateTime<Utc>,
    level: LogLevel,
    /// Cut at 3,000 characters for each part that was logged.
    message: String,
}

#[derive(Serialize, ToSchema)]
pub struct ConsoleMessageList {
    /// From the first to the last. The same message is only once in each upload.
    results: Vec<ConsoleMessage>,
    /// Pass it as `after` for the next page.
    next: Option<String>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct ConsolePage {
    /// Text in the message, in any case.
    search: Option<String>,
    #[param(inline)]
    level: Option<LogLevel>,
    /// 1 to 5,000, which is also the default.
    limit: Option<u32>,
    /// `next` of the page before.
    after: Option<String>,
}

/// The console messages of a recording, or those with a text.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/{session_id}/console",
    operation_id = "listRecordingConsole", tag = "session_recordings",
    params(("team_id" = i64, Path), ("session_id" = String, Path), ConsolePage),
    responses((status = 200, body = ConsoleMessageList), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn console(
    State(context): State<Context>,
    Path((team, session_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
    page: Result<Query<ConsolePage>, QueryRejection>,
) -> Result<Json<ConsoleMessageList>, ApiError> {
    #[derive(Deserialize)]
    struct Row {
        time_ms: i64,
        level: LogLevel,
        message: String,
        /// Text, since JSON numbers are not exact for all of them.
        hash: String,
    }
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    let page = query(page)?;
    let limit = check_limit(page.limit)?;
    let after: Option<(i64, u64)> = read_after(page.after.as_deref())?;
    check_exists(&context, team, &session_id).await?;
    let mut sql = String::from(
        "SELECT toUnixTimestamp64Milli(timestamp) AS time_ms, level, message, \
         toString(cityHash64(level, message)) AS hash FROM replay_console_logs FINAL \
         WHERE team_id = {team:Int64} AND session_id = {session:String}",
    );
    let search = page.search.filter(|text| !text.is_empty());
    if search.is_some() {
        sql.push_str(" AND positionCaseInsensitiveUTF8(message, {search:String}) > 0");
    }
    if page.level.is_some() {
        sql.push_str(" AND level = {level:String}");
    }
    if after.is_some() {
        sql.push_str(" AND (time_ms, cityHash64(level, message)) > ({after:Int64}, {hash:UInt64})");
    }
    // As for events: a page of long messages has fewer than asked for.
    let mut limit = limit;
    let mut rows: Vec<Row> = loop {
        let order = "ORDER BY time_ms, cityHash64(level, message)";
        let mut statement = context
            .clickhouse_read
            .statement(format!("{sql} {order} LIMIT {}", limit + 1))
            .param("team", team)
            .param("session", &session_id)
            .setting("output_format_json_quote_64bit_integers", 0);
        if let Some(search) = &search {
            statement = statement.param("search", search);
        }
        if let Some(level) = page.level {
            statement = statement.param("level", level.name());
        }
        if let Some((time, hash)) = after {
            statement = statement.param("after", time).param("hash", hash);
        }
        match super::rows(statement).await {
            Err(ApiError::Invalid {
                code: super::TOO_LARGE,
                ..
            }) if limit > 1 => limit = (limit / 4).max(1),
            rows => break rows?,
        }
    };
    let has_more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let last = rows.last().filter(|_| has_more);
    let next = last.map(|row| format!("{}:{}", row.time_ms, row.hash));
    let results = rows.into_iter().map(|row| ConsoleMessage {
        timestamp: DateTime::from_timestamp_millis(row.time_ms).unwrap_or_default(),
        level: row.level,
        message: row.message,
    });
    let results = results.collect();
    Ok(Json(ConsoleMessageList { results, next }))
}
