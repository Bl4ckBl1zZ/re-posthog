//! Runs compiled queries in ClickHouse, within limits.

use std::time::{Duration, Instant};

use app_core::clickhouse::{self, ClickHouse};
use app_core::context::Context;
use bytes::Bytes;
use chrono::{DateTime, SecondsFormat, Utc};
use chrono_tz::Tz;
use serde::Deserialize;
use serde_json::Value;
use tokio::runtime::Handle;
use uuid::Uuid;

use crate::hogql::{Compiled, ParamValue};

/// What one query may use. Not more than the profile of the read user allows, see
/// `clickhouse-users` in `deploy/compose.yml`: ClickHouse refuses queries that ask
/// for more.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub timeout: Duration,
    pub memory_bytes: u64,
    /// Larger groups and sorts go to the disk.
    pub spill_bytes: u64,
    pub read_rows: u64,
    pub result_bytes: u64,
    /// Rows times columns, and everything inside lists.
    pub result_values: usize,
    pub threads: u32,
    /// Queries with a higher number give way to those with a lower one.
    pub priority: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(60),
            memory_bytes: 700_000_000,
            spill_bytes: 300_000_000,
            read_rows: 2_000_000_000,
            result_bytes: 10_000_000,
            result_values: 400_000,
            threads: 2,
            priority: 1,
        }
    }
}

pub(crate) const TOO_MUCH_MEMORY: &str = "The query needs too much memory. Use a shorter time range, group by fewer values, or leave out very long texts.";

/// For queries that read the whole JSON of the events, which is most of the table.
const JSON_TIMEOUT: Duration = Duration::from_secs(180);

impl Limits {
    /// Some properties are only in the whole JSON, and half a year of it takes longer than
    /// other queries may.
    fn for_query(mut self, query: &Compiled) -> Self {
        if self.timeout >= Self::default().timeout && query.reads_whole_json() {
            self.timeout = JSON_TIMEOUT.max(self.timeout);
        }
        self
    }

    fn settings(&self) -> [(&'static str, u64); 25] {
        [
            ("max_execution_time", self.timeout.as_secs().max(1)),
            ("max_memory_usage", self.memory_bytes),
            ("max_threads", self.threads.into()),
            // Otherwise a server of 2 GB gives a query one thread, and a CPU has nothing to
            // do. The limits here are what protects the memory.
            ("max_threads_min_free_memory_per_thread", 0),
            ("priority", self.priority.into()),
            ("max_rows_to_read", self.read_rows),
            ("max_result_bytes", self.result_bytes),
            ("max_bytes_before_external_group_by", self.spill_bytes),
            ("max_bytes_before_external_sort", self.spill_bytes),
            // The answer waits in memory. Otherwise ClickHouse writes it to its disk
            // first.
            ("buffer_size", (2 * self.result_bytes).min(20_000_000)),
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
        ]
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
    /// There was no memory left, because of others. Alone it may work.
    #[error("The database is busy. Try again in a moment.")]
    Crowded,
    #[error(transparent)]
    Other(clickhouse::Error),
}

const TOO_SLOW: &str = "The query took too long. Use a shorter time range or fewer columns.";
const JOINED_BY_CONSTANT: &str =
    "The `ON` of a join must compare a column of each table, not a fixed value.";
pub(crate) const TOO_LARGE: &str = "The result is too large. Use a lower limit or fewer columns.";

#[derive(Deserialize)]
struct Body {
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

/// What queries may read from the table `sessions`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct StoredSessions {
    pub can_be_read: bool,
    pub have_counts: bool,
}

impl Database {
    pub fn of(context: &Context) -> Self {
        Self {
            read: context.clickhouse_read.clone(),
            control: context.clickhouse.clone(),
        }
    }

    /// The table `sessions` has every event with a session, and none of them is being made
    /// again.
    pub(crate) async fn stored_sessions(&self) -> StoredSessions {
        let ready = self.control.statement(
            "SELECT toUInt8(max(has_counts)) FROM sessions_ready
             WHERE NOT EXISTS (SELECT 1 FROM sessions_changed) HAVING count() > 0",
        );
        let ready = ready.timeout(Duration::from_secs(5)).execute().await;
        let ready = ready.unwrap_or_default();
        StoredSessions {
            can_be_read: !ready.is_empty(),
            have_counts: ready.starts_with(b"1"),
        }
    }
}

/// Stops the query when it is dropped before ClickHouse has answered. ClickHouse also
/// notices a closed connection, but not while it is busy with a large join.
struct StopOnDrop<H: Send + 'static> {
    control: ClickHouse,
    /// The id of the query, and what to keep while it runs.
    query: Option<(String, H)>,
}

impl<H: Send + 'static> Drop for StopOnDrop<H> {
    fn drop(&mut self) {
        let (Some((id, hold)), Ok(runtime)) = (self.query.take(), Handle::try_current()) else {
            return;
        };
        let control = self.control.clone();
        runtime.spawn(async move {
            stop(&control, &id).await;
            drop(hold);
        });
    }
}

/// Returns when the query has ended. Some functions do not look at time limits or
/// `KILL` until they are done.
async fn stop(control: &ClickHouse, id: &str) {
    let mut pause = Duration::from_millis(50);
    // A query that was just sent may not be in the list yet.
    let mut gone = 0;
    while gone < 2 {
        let kill = control
            .statement("KILL QUERY WHERE query_id = {id:String} ASYNC")
            .param("id", id)
            .timeout(Duration::from_secs(10));
        let killed = kill.execute().await;
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(Duration::from_secs(5));
        let running = control
            .statement("SELECT count() FROM system.processes WHERE query_id = {id:String}")
            .param("id", id)
            .timeout(Duration::from_secs(10));
        let running = running.execute().await;
        match (killed, running) {
            (Ok(_), Ok(count)) if count.as_ref() == b"0\n" => {
                gone += 1;
                pause = Duration::from_millis(300);
            }
            (Ok(_), Ok(_)) => gone = 0,
            (Err(error), _) | (_, Err(error)) => {
                gone = 0;
                tracing::warn!(%error, "could not stop a query");
            }
        }
    }
}

/// If the future is dropped, ClickHouse stops the query.
pub async fn execute(
    database: &Database,
    query: &Compiled,
    timezone: Tz,
    limits: Limits,
) -> Result<Rows, RunError> {
    let body = fetch(database, query, limits, ()).await?;
    Rows::read(&body, query, timezone)
}

/// Runs the query and gives ClickHouse's answer. `hold` is dropped when the query has
/// ended in ClickHouse, also if nobody waits for it any more.
pub(crate) async fn fetch<H: Send + 'static>(
    database: &Database,
    query: &Compiled,
    limits: Limits,
    hold: H,
) -> Result<Bytes, RunError> {
    let limits = limits.for_query(query);
    let id = Uuid::new_v4().to_string();
    let statement = statement(database, query, limits, "JSONCompact", &id)
        // ClickHouse does not count a result that it makes in one piece.
        .max_answer(limits.result_bytes);
    let mut stop = StopOnDrop {
        control: database.control.clone(),
        query: Some((id, hold)),
    };
    let start = Instant::now();
    let result = statement.execute().await;
    if !matches!(result, Err(clickhouse::Error::Unreachable(_))) {
        stop.query = None;
    }
    let body = result.map_err(|error| failed(error, query, start, limits))?;
    match count_values(&body) > limits.result_values {
        true => Err(RunError::Limit(TOO_LARGE)),
        false => Ok(body),
    }
}

/// For background work with many rows, outside of the queue that people wait in: use a
/// lower priority in `limits`.
pub async fn each_row(
    database: &Database,
    query: &Compiled,
    limits: Limits,
    each: impl FnMut(&[u8]) -> Result<(), RunError>,
) -> Result<(), RunError> {
    walk(database, query, limits, (), each).await
}

/// Runs the query and gives each row to `each` as a JSON list, while ClickHouse makes
/// them. For results that are too large to keep.
pub(crate) async fn walk<H: Send + 'static>(
    database: &Database,
    query: &Compiled,
    limits: Limits,
    hold: H,
    mut each: impl FnMut(&[u8]) -> Result<(), RunError>,
) -> Result<(), RunError> {
    enum Stopped {
        ClickHouse(clickhouse::Error),
        Here(RunError),
    }
    impl From<clickhouse::Error> for Stopped {
        fn from(error: clickhouse::Error) -> Self {
            Self::ClickHouse(error)
        }
    }
    let limits = limits.for_query(query);
    let id = Uuid::new_v4().to_string();
    let statement = statement(database, query, limits, "JSONCompactEachRow", &id)
        .setting("http_write_exception_in_output_format", 0);
    let mut stop = StopOnDrop {
        control: database.control.clone(),
        query: Some((id, hold)),
    };
    let lines = statement.lines(|line| each(line).map_err(Stopped::Here));
    let start = Instant::now();
    let result = lines.await;
    if matches!(
        result,
        Ok(()) | Err(Stopped::ClickHouse(clickhouse::Error::Rejected { .. }))
    ) {
        stop.query = None;
    }
    result.map_err(|error| match error {
        Stopped::ClickHouse(error) => failed(error, query, start, limits),
        Stopped::Here(error) => error,
    })
}

fn statement<'a>(
    database: &'a Database,
    query: &Compiled,
    limits: Limits,
    format: &str,
    id: &str,
) -> clickhouse::Statement<'a> {
    let statement = database
        .read
        .statement(format!("{}\nFORMAT {format}", query.sql));
    let mut statement = statement.setting("query_id", id);
    for (index, param) in query.params.0.iter().enumerate() {
        let name = format!("p{index}");
        statement = match &param.value {
            ParamValue::Text(text) => statement.param(&name, text),
            ParamValue::List(list) => statement.param_array(&name, list),
        };
    }
    for (name, value) in limits.settings() {
        statement = statement.setting(name, value);
    }
    if query.finds_null {
        statement = statement.setting("transform_null_in", 1);
    }
    statement
        .setting("result_overflow_mode", "throw")
        .setting("read_overflow_mode", "throw")
        .setting("timeout_overflow_mode", "throw")
        // With an offset, unlike the default.
        .setting("date_time_output_format", "iso")
        // ClickHouse stops first, and says so.
        .timeout(limits.timeout + Duration::from_secs(5))
}

/// At most how many values are in the JSON text, without reading them.
pub(crate) fn count_values(json: &[u8]) -> usize {
    let (mut count, mut text, mut escaped) = (0, false, false);
    for byte in json {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if text => escaped = true,
            b'"' => text = !text,
            b',' | b'[' | b'{' if !text => count += 1,
            _ => {}
        }
    }
    count
}

impl Rows {
    pub(crate) fn read(body: &[u8], query: &Compiled, timezone: Tz) -> Result<Self, RunError> {
        let answer: Body =
            serde_json::from_slice(body).map_err(|error| RunError::Other(error.into()))?;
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
        Ok(Self {
            columns: query.columns.clone(),
            types,
            rows,
            has_more,
        })
    }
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

/// ClickHouse does not always stop in time. Then the connection ends here, which is not
/// the same as a database that cannot be reached.
fn failed(error: clickhouse::Error, query: &Compiled, start: Instant, limits: Limits) -> RunError {
    match error {
        clickhouse::Error::Unreachable(_) if start.elapsed() >= limits.timeout => {
            RunError::Limit(TOO_SLOW)
        }
        error => explain(error, query),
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
        clickhouse::Error::Result(_) | clickhouse::Error::NotDeleted => {
            return RunError::Other(error);
        }
    };
    match code {
        159 | 160 | 209 => RunError::Limit(TOO_SLOW),
        // The message says whose limit it was: that of the server, of all queries of
        // people, or of this query.
        241 if message.contains("(total)") || message.contains("User memory limit") => {
            RunError::Crowded
        }
        241 => RunError::Limit(TOO_MUCH_MEMORY),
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
        403 => RunError::Query(JOINED_BY_CONSTANT.into()),
        427 => RunError::Query("A regular expression is not valid.".into()),
        6 | 26 | 27 | 32 | 38 | 41 | 72 | 117 | 376 | 675 | 676 => {
            RunError::Query("A text cannot be read as a number, date or id.".into())
        }
        // Wrong types or arguments.
        1 | 35 | 36 | 42 | 43 | 44 | 48 | 53 | 59 | 69 | 70 | 92 | 125 | 128 | 130 | 131 | 169
        | 170 | 179 | 190 | 207 | 258 | 351 | 386 | 407 | 435 | 457 | 543 | 636 | 721 => {
            RunError::Query(match translate(message, query) {
                Some(message) => format!("ClickHouse: {message}"),
                None => "A function or operator got values of a type it cannot use.".into(),
            })
        }
        // Our fault: broken SQL, a limit that the read user may not set, no access,
        // a table that is missing, or an internal error.
        10
        | 46
        | 47
        | 49
        | 60
        | 62
        | 81
        | 115
        | 164
        | 192..=194
        | 452
        | 456
        | 497
        | 516
        | 1000.. => RunError::Other(error),
        _ => {
            tracing::warn!(code, "unknown ClickHouse error for a query");
            RunError::Query(match translate(message, query) {
                Some(message) => format!("ClickHouse: {message}"),
                None => format!("ClickHouse cannot run this query (error {code})."),
            })
        }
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
        "session_key",
        "entry_url",
        "first_event",
        "least_page",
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

    /// The whole JSON gives more time to usual queries, and never less to insights.
    #[test]
    fn whole_json_never_shortens_the_time() {
        let query = parse_query("SELECT properties.$set FROM events").unwrap();
        let query = compile(&query, &Environment::new(TeamId(1)), &Options::default()).unwrap();
        assert!(query.reads_whole_json());
        let time = |timeout| {
            let limits = Limits {
                timeout,
                ..Limits::default()
            };
            limits.for_query(&query).timeout
        };
        assert_eq!(time(Limits::default().timeout), JSON_TIMEOUT);
        let longer = JSON_TIMEOUT + Duration::from_secs(1);
        assert_eq!(time(longer), longer);
    }

    fn message(hogql: &str, answer: &str) -> Option<String> {
        let query = parse_query(hogql).ok()?;
        let compiled = compile(&query, &Environment::new(TeamId(1)), &Options::default()).ok()?;
        translate(answer, &compiled)
    }

    #[test]
    fn whose_memory_was_too_small() {
        let query = parse_query("SELECT 1").unwrap();
        let environment = Environment::new(TeamId(1));
        let query = compile(&query, &environment, &Options::default()).unwrap();
        let explained = |message: &str| {
            let message = message.to_owned();
            explain(clickhouse::Error::Rejected { code: 241, message }, &query)
        };
        for others in [
            "(total) memory limit exceeded: would use 1.60 GiB",
            "User memory limit exceeded: would use 1.10 GiB",
        ] {
            assert!(matches!(explained(others), RunError::Crowded), "{others}");
        }
        let own = "Query memory limit exceeded: would use 700.00 MiB";
        assert!(matches!(explained(own), RunError::Limit(_)));
    }

    /// ClickHouse is there but does not answer, or is not there.
    #[tokio::test]
    async fn slow_is_not_busy() {
        let query = parse_query("SELECT 1").unwrap();
        let environment = Environment::new(TeamId(1));
        let query = compile(&query, &environment, &Options::default()).unwrap();
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = silent.local_addr().unwrap().port();
        let database = |port: u16| {
            let client = ClickHouse::new(clickhouse::Config {
                url: format!("http://127.0.0.1:{port}"),
                database: "analytics".into(),
                user: "reader".into(),
                password: app_core::config::Hidden(String::new()),
                read_only: true,
            });
            let client = client.unwrap();
            Database {
                read: client.clone(),
                control: client,
            }
        };
        let limits = Limits {
            timeout: Duration::from_secs(1),
            ..Limits::default()
        };
        let slow = database(port);
        let (fetched, walked) = tokio::join!(
            fetch(&slow, &query, limits, ()),
            walk(&slow, &query, limits, (), |_| Ok(())),
        );
        for error in [fetched.unwrap_err(), walked.unwrap_err()] {
            assert!(matches!(error, RunError::Limit(TOO_SLOW)), "{error:?}");
        }
        drop(silent);
        let error = fetch(&database(port), &query, limits, ())
            .await
            .unwrap_err();
        assert!(matches!(error, RunError::Busy), "{error:?}");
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

    /// The limits of the read user, in `deploy/compose.yml` or a copy of that part.
    fn deployed(profile: &str) {
        for (name, value) in Limits::default().settings() {
            let Some((_, rest)) = profile.split_once(&format!("<{name}><min>")) else {
                continue;
            };
            let max = rest.split_once("<max>").unwrap().1;
            let max: u64 = max.split_once('<').unwrap().0.parse().unwrap();
            assert!(
                value <= max,
                "{name} is {value}, and at most {max} is allowed"
            );
        }
        assert!(profile.contains("<max_threads><min>"));
    }

    #[test]
    fn the_deployed_profile_allows_the_limits() {
        deployed(include_str!("../tests/read-profile.xml"));
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../deploy/compose.yml");
        if let Ok(compose) = std::fs::read_to_string(root) {
            deployed(&compose);
        }
    }

    #[test]
    fn counts_values() {
        for (json, count) in [
            (r#"[]"#, 1),
            (r#"[["a,[\",{", 1], [[2, 3]]]"#, 7),
            (r#"{"data": [[1],[2]]}"#, 5),
        ] {
            assert_eq!(count_values(json.as_bytes()), count, "{json}");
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
