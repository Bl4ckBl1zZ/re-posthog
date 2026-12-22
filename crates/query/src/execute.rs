//! Runs compiled queries in ClickHouse, within limits.

use std::time::Duration;

use app_core::clickhouse::{self, ClickHouse};
use app_core::context::Context;
use app_core::error::ApiError;
use chrono::{DateTime, SecondsFormat, Utc};
use chrono_tz::Tz;
use serde::Deserialize;
use serde_json::Value;
use tokio::runtime::Handle;
use uuid::Uuid;

use crate::hogql::{Compiled, ParamValue};

/// What one query may use.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub timeout: Duration,
    pub memory_bytes: u64,
    pub read_rows: u64,
    pub result_bytes: u64,
    pub threads: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(60),
            memory_bytes: 1_000_000_000,
            read_rows: 2_000_000_000,
            result_bytes: 100_000_000,
            threads: 4,
        }
    }
}

/// The result of a query.
#[derive(Debug, Clone, Default)]
pub struct Rows {
    pub columns: Vec<String>,
    /// ClickHouse's names of the types.
    pub types: Vec<String>,
    /// Times are text in ISO 8601, in the time zone of the team.
    pub rows: Vec<Vec<Value>>,
    /// The query had no limit of its own, and there are more rows.
    pub has_more: bool,
    /// About how much memory the rows need.
    pub bytes: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// The query asks for something impossible, such as adding a number to a list.
    /// The text is for its author, and can hold values from the data: never log it.
    #[error("{0}")]
    Query(String),
    /// Too slow or too large.
    #[error("{0}")]
    Limit(&'static str),
    #[error("The database is busy. Try again in a moment.")]
    Busy,
    #[error(transparent)]
    Other(clickhouse::Error),
}

impl From<RunError> for ApiError {
    fn from(error: RunError) -> Self {
        match error {
            RunError::Query(message) => Self::invalid("query", message),
            RunError::Limit(message) => Self::Invalid {
                code: "query_limit",
                detail: message.to_owned(),
                attr: Some("query".to_owned()),
            },
            RunError::Busy => Self::Unavailable(RunError::Busy.to_string()),
            RunError::Other(error) => Self::internal(error),
        }
    }
}

const TOO_LARGE: &str = "The result is too large. Use a lower limit or fewer columns.";

#[derive(Deserialize)]
struct Answer {
    meta: Vec<Meta>,
    data: Vec<Vec<Value>>,
}

#[derive(Deserialize)]
struct Meta {
    r#type: String,
}

/// The two ways to ClickHouse.
#[derive(Clone)]
pub struct Database {
    /// Runs the queries, and cannot write.
    pub read: ClickHouse,
    /// Only stops them.
    pub control: ClickHouse,
}

impl Database {
    pub fn of(context: &Context) -> Self {
        Self {
            read: context.clickhouse_read.clone(),
            control: context.clickhouse.clone(),
        }
    }
}

/// Stops the query when it is dropped before ClickHouse has answered. ClickHouse also
/// notices a closed connection, but not while it is busy with a large join.
struct StopOnDrop<'a> {
    control: &'a ClickHouse,
    id: Option<String>,
}

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        let (Some(id), Ok(runtime)) = (self.id.take(), Handle::try_current()) else {
            return;
        };
        let control = self.control.clone();
        runtime.spawn(async move {
            let stop = control
                .statement("KILL QUERY WHERE query_id = {id:String} ASYNC")
                .param("id", id)
                .timeout(Duration::from_secs(10));
            if let Err(error) = stop.execute().await {
                tracing::warn!(%error, "could not stop a query");
            }
        });
    }
}

/// If the future is dropped, ClickHouse stops the query.
pub async fn execute(
    database: &Database,
    query: &Compiled,
    timezone: Tz,
    limits: Limits,
) -> Result<Rows, RunError> {
    let id = Uuid::new_v4().to_string();
    let statement = database
        .read
        .statement(format!("{}\nFORMAT JSONCompact", query.sql));
    let mut statement = statement.setting("query_id", &id);
    for (index, param) in query.params.0.iter().enumerate() {
        let name = format!("p{index}");
        statement = match &param.value {
            ParamValue::Text(text) => statement.param(&name, text),
            ParamValue::List(list) => statement.param_array(&name, list),
        };
    }
    let spill = limits.memory_bytes / 2;
    let settings: [(&str, u64); 22] = [
        ("max_execution_time", limits.timeout.as_secs().max(1)),
        ("max_memory_usage", limits.memory_bytes),
        ("max_threads", limits.threads.into()),
        ("max_rows_to_read", limits.read_rows),
        ("max_result_bytes", limits.result_bytes),
        ("max_bytes_before_external_group_by", spill),
        ("max_bytes_before_external_sort", spill),
        ("max_query_size", 4_000_000),
        ("max_ast_elements", 500_000),
        ("max_expanded_ast_elements", 1_000_000),
        ("max_ast_depth", 5_000),
        ("max_parser_depth", 5_000),
        ("max_parser_backtracks", 10_000_000),
        // The same key is always in the same partition.
        ("do_not_merge_across_partitions_select_final", 1),
        // Text that is compared with a number and similar.
        ("join_use_nulls", 0),
        ("aggregate_functions_null_for_empty", 0),
        ("transform_null_in", 0),
        // Otherwise a wrong pattern of a user is an error of the server.
        ("reject_expensive_hyperscan_regexps", 1),
        ("output_format_json_quote_64bit_integers", 0),
        ("output_format_json_quote_denormals", 0),
        ("allow_suspicious_types_in_group_by", 1),
        ("allow_suspicious_types_in_order_by", 1),
    ];
    for (name, value) in settings {
        statement = statement.setting(name, value);
    }
    let statement = statement
        .setting("result_overflow_mode", "throw")
        .setting("read_overflow_mode", "throw")
        .setting("timeout_overflow_mode", "throw")
        // With an offset, unlike the default.
        .setting("date_time_output_format", "iso")
        // ClickHouse stops first, and says so.
        .timeout(limits.timeout + Duration::from_secs(5));
    let mut stop = StopOnDrop {
        control: &database.control,
        id: Some(id),
    };
    let result = statement.execute().await;
    if !matches!(result, Err(clickhouse::Error::Unreachable(_))) {
        stop.id = None;
    }
    let body = result.map_err(|error| explain(error, query))?;
    let bytes = body.len();
    // ClickHouse does not count a result that it makes in one piece.
    if bytes as u64 > limits.result_bytes {
        return Err(RunError::Limit(TOO_LARGE));
    }
    let answer: Answer =
        serde_json::from_slice(&body).map_err(|error| RunError::Other(error.into()))?;
    let types: Vec<String> = answer.meta.into_iter().map(|meta| meta.r#type).collect();
    let mut rows = answer.data;
    let limit = query.limit.and_then(|limit| usize::try_from(limit).ok());
    let has_more = limit.is_some_and(|limit| rows.len() > limit);
    if let Some(limit) = limit {
        rows.truncate(limit);
    }
    for (column, kind) in types.iter().enumerate() {
        if !kind.contains("DateTime") {
            continue;
        }
        for row in &mut rows {
            if let Some(value) = row.get_mut(column) {
                localize(value, timezone);
            }
        }
    }
    Ok(Rows {
        columns: query.columns.clone(),
        types,
        rows,
        has_more,
        // Values take more room than their text.
        bytes: bytes.saturating_mul(3),
    })
}

/// Turns UTC times into the time zone, also inside lists. Other texts in the same
/// list that are written exactly like a time in UTC are changed as well; both mean
/// the same moment.
fn localize(value: &mut Value, timezone: Tz) {
    match value {
        Value::String(text) => {
            let is_time = text.len() >= 20 && text.ends_with('Z') && text.is_char_boundary(10);
            if !is_time {
                return;
            }
            if let Ok(time) = DateTime::parse_from_rfc3339(text) {
                *text = write_time(time.to_utc(), timezone);
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|item| localize(item, timezone)),
        Value::Object(map) => map.values_mut().for_each(|item| localize(item, timezone)),
        _ => {}
    }
}

pub(crate) fn write_time(time: DateTime<Utc>, timezone: Tz) -> String {
    let format = match time.timestamp_subsec_micros() {
        0 => SecondsFormat::Secs,
        _ => SecondsFormat::Micros,
    };
    match timezone {
        Tz::UTC => time.to_rfc3339_opts(format, true),
        _ => time.with_timezone(&timezone).to_rfc3339_opts(format, false),
    }
}

/// Says what is wrong in the words of the query. Messages of ClickHouse have names
/// and conditions that the author did not write, so only some of them are used, and
/// only their beginning.
fn explain(error: clickhouse::Error, query: &Compiled) -> RunError {
    let (code, message) = match &error {
        clickhouse::Error::Rejected { code, message } => (*code, message.as_str()),
        clickhouse::Error::TooLarge => {
            return RunError::Limit(
                "The texts in this query are too long. Use fewer or shorter ones.",
            );
        }
        clickhouse::Error::Unreachable(_) => return RunError::Busy,
        clickhouse::Error::Result(_) => return RunError::Other(error),
    };
    match code {
        159 | 160 | 209 => {
            RunError::Limit("The query took too long. Use a shorter time range or fewer columns.")
        }
        241 => RunError::Limit(
            "The query needs too much memory. Use a shorter time range, or group by fewer values.",
        ),
        158 | 307 => RunError::Limit("The query reads too much data. Use a shorter time range."),
        396 => RunError::Limit(TOO_LARGE),
        202 | 203 | 242 | 243 | 252 | 425 | 473 => RunError::Busy,
        184 => RunError::Query(
            "An aggregate function is used inside another one or where rows are filtered.".into(),
        ),
        215 => RunError::Query(
            "A column is neither in `GROUP BY` nor inside an aggregate function.".into(),
        ),
        153 => RunError::Query("A number is divided by zero.".into()),
        427 => RunError::Query("A regular expression is not valid.".into()),
        6 | 27 | 38 | 41 | 72 | 376 => {
            RunError::Query("A text cannot be read as a number, date or id.".into())
        }
        // Wrong types or arguments.
        35 | 36 | 42 | 43 | 44 | 53 | 69 | 70 | 125 | 128 | 130 | 131 | 169 | 179 | 190 | 207
        | 258 | 351 | 386 | 407 | 435 | 456 | 457 | 543 | 636 => {
            RunError::Query(match translate(message, query) {
                Some(message) => format!("ClickHouse: {message}"),
                None => "A function or operator got values of a type it cannot use.".into(),
            })
        }
        _ => RunError::Other(error),
    }
}

/// The first sentence, with the names from the query. `None` if internal names are
/// left in it.
fn translate(message: &str, query: &Compiled) -> Option<String> {
    let message = message.split_once("DB::Exception: ")?.1;
    let ends = [
        ": While ",
        ": while ",
        ": In scope",
        ". In scope",
        " In scope",
        "(version",
        " (in query",
        ". (",
        "SELECT",
        "Stack trace",
        "\n",
    ];
    let end = ends.iter().filter_map(|end| message.find(end)).min();
    let message = &message[..end.unwrap_or(message.len())];
    let mut out = String::new();
    let mut rest = message;
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    while let Some(start) = rest.find(is_name) {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let word = &rest[..rest.find(|c| !is_name(c)).unwrap_or(rest.len())];
        rest = &rest[word.len()..];
        let label = query
            .labels
            .iter()
            .find(|(name, _)| name.to_string() == word);
        match label {
            // `t0.c1` is written as `c1` alone.
            Some((_, _)) if word.starts_with('t') && rest.starts_with('.') => rest = &rest[1..],
            Some((_, label)) => out.push_str(label),
            None => out.push_str(word),
        }
    }
    out.push_str(rest);
    let internal = [
        "team_id",
        "FINAL",
        "person_overrides",
        "cohort_members",
        "replay_blocks",
        "type_index",
        "__table",
        "_subquery",
        "{p",
        "is_deleted",
        "Tuple(cohort_id",
    ];
    let generated = |name: &str| {
        let (kind, number) = name.split_at_checked(1).unwrap_or(("", ""));
        kind.bytes().all(|c| c.is_ascii_lowercase())
            && !number.is_empty()
            && number.bytes().all(|c| c.is_ascii_digit())
    };
    let words = out.split(|c| !is_name(c));
    let hidden = words.filter(|word| generated(word)).any(|word| {
        // A column of the author can have such a name too.
        !query.labels.iter().any(|(_, label)| label == word)
    });
    let leaks = hidden || internal.iter().any(|name| out.contains(name));
    let out = out.trim().trim_end_matches(['.', ':']).to_owned();
    (!leaks && !out.is_empty()).then(|| {
        let cut = out
            .char_indices()
            .nth(300)
            .map_or(out.len(), |(end, _)| end);
        format!("{}.", &out[..cut])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::ids::TeamId;

    use crate::hogql::{Environment, Options, compile, parse_query};

    fn message(hogql: &str, answer: &str) -> Option<String> {
        let query = parse_query(hogql).ok()?;
        let compiled = compile(&query, &Environment::new(TeamId(1)), &Options::default()).ok()?;
        translate(answer, &compiled)
    }

    #[test]
    fn messages_use_the_names_of_the_query() {
        let answer = "Code: 43. DB::Exception: Illegal type Array(String) of argument t0.c1 of \
            function plus: In scope SELECT * FROM events FINAL WHERE team_id = 1. (ILLEGAL)";
        assert_eq!(
            message("SELECT event FROM events", answer).as_deref(),
            Some("Illegal type Array(String) of argument event of function plus.")
        );
        for secret in [
            "Code: 1. DB::Exception: Bad r.team_id here",
            "Code: 1. DB::Exception: Bad c999 here",
            "Code: 1. DB::Exception: Bad {p0:String} here",
            "nothing",
        ] {
            assert_eq!(
                message("SELECT event FROM events", secret),
                None,
                "{secret}"
            );
        }
    }

    #[test]
    fn times_get_the_offset_of_the_team() {
        let time = |text: &str, zone| {
            let mut value = serde_json::json!([text]);
            localize(&mut value, zone);
            value[0].as_str().map(str::to_owned)
        };
        let berlin = Tz::Europe__Berlin;
        assert_eq!(
            time("2024-07-01T10:00:00Z", Tz::UTC).as_deref(),
            Some("2024-07-01T10:00:00Z")
        );
        assert_eq!(
            time("2024-07-01T10:00:00.500000Z", berlin).as_deref(),
            Some("2024-07-01T12:00:00.500000+02:00")
        );
        assert_eq!(
            time("a long text that ends in Z", berlin).as_deref(),
            Some("a long text that ends in Z")
        );
    }
}
