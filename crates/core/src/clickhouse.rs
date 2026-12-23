//! Small ClickHouse client over HTTP.

use std::fmt;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use serde::de::DeserializeOwned;
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::config::Hidden;
use crate::deletes::Locks;
use crate::error::ApiError;

/// Waits for a place in `room`, for queries that do not go through the query engine. Take one
/// at a time, or two of a kind can wait for each other.
pub async fn turn(room: &'static Semaphore) -> Result<SemaphorePermit<'static>, ApiError> {
    let turn = tokio::time::timeout(Duration::from_secs(30), room.acquire()).await;
    turn.ok().and_then(Result::ok).ok_or_else(|| {
        let detail = "Too many queries are running. Try again in a moment.";
        ApiError::Unavailable(detail.into())
    })
}

#[derive(Debug, Clone)]
pub struct Config {
    /// For example `http://127.0.0.1:8123`.
    pub url: String,
    pub database: String,
    pub user: String,
    pub password: Hidden,
    /// Sends `readonly = 2` with every statement: no writes, but limits can be set.
    pub read_only: bool,
}

#[derive(thiserror::Error)]
pub enum Error {
    /// ClickHouse refused or stopped the statement. The code is its own, such as 62
    /// for a syntax error. Part of an insert may be stored: send the same data with
    /// the same token again, and never drop a batch because of this error.
    ///
    /// The message can hold values from the data or the parameters. Never log it. Show
    /// it only to the person whose query it is.
    #[error("ClickHouse error {code}")]
    Rejected { code: u32, message: String },
    /// No usable answer. A write may or may not have happened.
    #[error("ClickHouse is not reachable: {0}")]
    Unreachable(String),
    /// The parameters do not fit in a request, which has room for about 60 KB. Send
    /// long lists in parts of up to 1,000 values. Trying again does not help.
    #[error("the parameters are too large")]
    TooLarge,
    /// Rows were left after a delete was repeated. See `delete_rows`.
    #[error("rows are left after a delete")]
    NotDeleted,
    #[error("unexpected ClickHouse result: {0}")]
    Result(#[from] serde_json::Error),
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

impl Error {
    /// The same statement can work later, for example when memory is free again.
    pub fn is_temporary(&self) -> bool {
        match self {
            Self::Unreachable(_) | Self::NotDeleted => true,
            // Timeouts, too many queries or parts, memory, disk space, read-only
            // tables, shutdown.
            Self::Rejected { code, .. } => matches!(
                code,
                159 | 160 | 173 | 202 | 209 | 210 | 236 | 241 | 242 | 243 | 252 | 394 | 425 | 473
            ),
            Self::TooLarge | Self::Result(_) => false,
        }
    }
}

/// The first setting that is not allowed. No limit, 0, is not allowed either.
fn beyond(query: &[(String, String)]) -> Option<&(String, String)> {
    query.iter().find(|(name, value)| {
        let limit = READ_LIMITS.iter().find(|(limited, _)| limited == name);
        limit.is_some_and(|(_, max)| !value.parse().is_ok_and(|asked| (1..=*max).contains(&asked)))
    })
}

/// A safety net: a query that asks for too much gets what is allowed.
fn lower(query: &mut [(String, String)]) {
    for (name, value) in query {
        let limit = READ_LIMITS.iter().find(|(limited, _)| limited == name);
        if let Some((_, limit)) = limit
            && value.parse().is_ok_and(|value: u64| value > *limit)
        {
            tracing::warn!(name, asked = %value, limit, "lowered a setting of a query");
            *value = limit.to_string();
        }
    }
}

/// What fits in a URL, with some room for settings.
const MAX_URL: usize = 64_000;

/// The most that the user for reading may ask for in `deploy/compose.yml`. ClickHouse
/// refuses a query that asks for more, so the client lowers the number.
const READ_LIMITS: [(&str, u64); 5] = [
    ("max_execution_time", 300),
    ("max_memory_usage", 1 << 30),
    ("max_threads", 2),
    ("max_bytes_before_external_group_by", 384 << 20),
    ("max_bytes_before_external_sort", 384 << 20),
];

#[derive(Clone)]
pub struct ClickHouse {
    http: reqwest::Client,
    config: Config,
    deletes: Locks,
    is_limited: bool,
    is_strict: bool,
}

/// One statement. Values go in as parameters, `{name:Type}` in the SQL, and never
/// into the text.
#[must_use]
pub struct Statement<'a> {
    client: &'a ClickHouse,
    sql: String,
    query: Vec<(String, String)>,
    timeout: Duration,
    max_answer: u64,
}

impl ClickHouse {
    pub fn new(config: Config) -> Result<Self, Error> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|error| Error::Unreachable(error.to_string()))?;
        let deletes = Locks::default();
        Ok(Self {
            http,
            config,
            deletes,
            is_limited: false,
            is_strict: false,
        })
    }

    /// For the user for reading of our own ClickHouse, whose limits are known: lowers
    /// settings that ask for more. Not for the ClickHouse of somebody else.
    pub fn limited(mut self) -> Self {
        self.is_limited = true;
        self
    }

    /// For tests, whose ClickHouse has no user with limits: refuses what such a user may
    /// not set, as ClickHouse does on a server. So a caller that asks for too much is found.
    pub fn strict(mut self) -> Self {
        self.is_strict = true;
        self
    }

    pub(crate) fn deletes(&self) -> &Locks {
        &self.deletes
    }

    pub fn database(&self) -> &str {
        &self.config.database
    }

    pub fn statement(&self, sql: impl Into<String>) -> Statement<'_> {
        let query = vec![("database".into(), self.config.database.clone())];
        Statement {
            client: self,
            sql: sql.into(),
            query,
            timeout: Duration::from_secs(60),
            max_answer: u64::MAX,
        }
    }
}

impl Statement<'_> {
    /// A parameter in ClickHouse's text form.
    pub fn param(mut self, name: &str, value: impl ToString) -> Self {
        let value = escape(&value.to_string());
        self.query.push((format!("param_{name}"), value));
        self
    }

    /// A parameter of type `Array(String)` or `Array(UUID)`. For numbers, use
    /// [`param`](Self::param) with text such as `[1,2]`.
    pub fn param_array(
        mut self,
        name: &str,
        values: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Self {
        let mut array = String::from("[");
        for value in values {
            if array.len() > 1 {
                array.push(',');
            }
            let value = value.as_ref().replace('\\', "\\\\").replace('\'', "\\'");
            array.push('\'');
            array.push_str(&value);
            array.push('\'');
        }
        array.push(']');
        // ClickHouse unescapes arrays only once, unlike other values.
        self.query.push((format!("param_{name}"), array));
        self
    }

    pub fn setting(mut self, name: &str, value: impl ToString) -> Self {
        self.query.push((name.into(), value.to_string()));
        self
    }

    /// How long to wait, 60 seconds if not set. ClickHouse also stops the query.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// A longer answer becomes an error with ClickHouse's code for that, 396.
    pub fn max_answer(mut self, bytes: u64) -> Self {
        self.max_answer = bytes;
        self
    }

    /// Runs it and returns the raw answer.
    pub async fn execute(self) -> Result<Bytes, Error> {
        let Self {
            client,
            sql,
            query,
            timeout,
            max_answer,
        } = self;
        client.send(query, sql.into(), timeout, max_answer).await
    }

    /// Runs it and returns the answer in parts, for answers that do not fit in memory.
    pub async fn read(self) -> Result<Answer, Error> {
        let request = self
            .client
            .request(self.query, self.sql.into(), self.timeout, true)?;
        let mut response = self.client.start(request).await?;
        let code = exception_code(&response);
        if code.is_some() || !response.status().is_success() {
            let body = body(&mut response, MAX_LINE).await?;
            return Err(refused(code, &body));
        }
        Ok(Answer(response))
    }

    /// Runs it and gives each line of the answer to `each` while it arrives, so that
    /// long answers need little memory. For `FORMAT JSONCompactEachRow`.
    pub async fn lines<E: From<Error>>(
        self,
        mut each: impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let request = self
            .client
            .request(self.query, self.sql.into(), self.timeout, false)?;
        let mut response = self.client.start(request).await?;
        let code = exception_code(&response);
        if code.is_some() || !response.status().is_success() {
            let body = body(&mut response, MAX_LINE).await?;
            return Err(refused(code, &body).into());
        }
        let mut rest = BytesMut::new();
        while let Some(part) = response.chunk().await.map_err(unreachable)? {
            rest.extend_from_slice(&part);
            while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
                let line = rest.split_to(end + 1);
                let line = line.trim_ascii();
                if line.starts_with(b"[") && line.ends_with(b"]") {
                    each(line)?;
                } else if !line.is_empty() {
                    // An error after the first rows, which comes as text.
                    let mut text = line.to_vec();
                    text.push(b' ');
                    text.extend_from_slice(&rest);
                    text.extend_from_slice(&body(&mut response, MAX_LINE).await?);
                    return Err(refused(late_code(&text), &text).into());
                }
            }
            if rest.len() as u64 > MAX_LINE {
                let message = "a row is too long".to_owned();
                return Err(Error::Rejected { code: 396, message }.into());
            }
        }
        match rest.trim_ascii() {
            [] => Ok(()),
            text => Err(refused(late_code(text), text).into()),
        }
    }

    /// Reads all rows. The SQL must not have a `FORMAT`.
    pub async fn rows<T: DeserializeOwned>(mut self) -> Result<Vec<T>, Error> {
        self.sql.push_str("\nFORMAT JSONEachRow");
        let body = self.execute().await?;
        let lines = body
            .split(|&byte| byte == b'\n')
            .filter(|line| !line.is_empty());
        lines
            .map(|line| Ok(serde_json::from_slice(line)?))
            .collect()
    }

    /// Sends `data` after the SQL, which ends in `FORMAT ...`. With a token, the
    /// same insert sent again is ignored. Inserts into `events` need the setting
    /// `max_partitions_per_insert_block = 0`.
    pub async fn insert(mut self, data: Bytes, token: Option<&str>) -> Result<(), Error> {
        if let Some(token) = token {
            self = self.setting("insert_deduplication_token", token);
        }
        // Otherwise ClickHouse may answer before the rows are stored.
        self = self.setting("async_insert", 0);
        self.query
            .push(("query".into(), std::mem::take(&mut self.sql)));
        let Self {
            client,
            query,
            timeout,
            ..
        } = self;
        client.send(query, data.into(), timeout, u64::MAX).await?;
        Ok(())
    }
}

/// See [`Statement::read`].
pub struct Answer(reqwest::Response);

impl Answer {
    /// `None` at the end.
    pub async fn part(&mut self) -> Result<Option<Bytes>, Error> {
        self.0.chunk().await.map_err(unreachable)
    }
}

/// At most this much of an answer that is read by line is in memory.
const MAX_LINE: u64 = 64_000_000;

/// The URL has the parameters, which must not reach the logs.
fn unreachable(error: reqwest::Error) -> Error {
    Error::Unreachable(error.without_url().to_string())
}

fn exception_code(response: &reqwest::Response) -> Option<u32> {
    let code = response.headers().get("X-ClickHouse-Exception-Code")?;
    code.to_str().ok()?.parse().ok()
}

/// `Code: 241. DB::Exception: …`
fn late_code(text: &[u8]) -> Option<u32> {
    let text = String::from_utf8_lossy(text);
    let (_, rest) = text.split_once("Code: ")?;
    rest.split_once('.')?.0.parse().ok()
}

fn refused(code: Option<u32>, body: &[u8]) -> Error {
    let message = String::from_utf8_lossy(body).trim().to_owned();
    match code {
        Some(code) => Error::Rejected { code, message },
        None => Error::Unreachable(message),
    }
}

async fn body(response: &mut reqwest::Response, max: u64) -> Result<Bytes, Error> {
    let mut body = BytesMut::new();
    while let Some(part) = response.chunk().await.map_err(unreachable)? {
        if (body.len() + part.len()) as u64 > max {
            let message = "the answer is too long".to_owned();
            return Err(Error::Rejected { code: 396, message });
        }
        body.extend_from_slice(&part);
    }
    Ok(body.freeze())
}

impl ClickHouse {
    async fn send(
        &self,
        query: Vec<(String, String)>,
        data: reqwest::Body,
        timeout: Duration,
        max_answer: u64,
    ) -> Result<Bytes, Error> {
        let request = self.request(query, data, timeout, true)?;
        let mut response = self.start(request).await?;
        let code = exception_code(&response);
        let ok = response.status().is_success();
        let body = body(&mut response, max_answer).await?;
        match code {
            None if ok => Ok(body),
            code => Err(refused(code, &body)),
        }
    }

    async fn start(&self, request: reqwest::Request) -> Result<reqwest::Response, Error> {
        self.http.execute(request).await.map_err(unreachable)
    }

    /// `waits`: for the end of the query. Without that, an error after the first rows
    /// comes with status 200.
    fn request(
        &self,
        mut query: Vec<(String, String)>,
        body: reqwest::Body,
        timeout: Duration,
        waits: bool,
    ) -> Result<reqwest::Request, Error> {
        if !query.iter().any(|(name, _)| name == "max_execution_time") {
            let seconds = timeout.as_secs().max(1).to_string();
            query.push(("max_execution_time".into(), seconds));
        }
        if self.is_strict
            && let Some((name, value)) = beyond(&query)
        {
            let message = format!("the user for reading may not set {name} to {value}");
            return Err(Error::Rejected { code: 452, message });
        }
        if self.is_limited {
            lower(&mut query);
        }
        if self.config.read_only {
            query.retain(|(name, _)| name != "readonly");
            query.push(("readonly".into(), "2".into()));
        }
        let request = self
            .http
            .post(&self.config.url)
            .header("X-ClickHouse-User", &self.config.user)
            .header("X-ClickHouse-Key", &self.config.password.0)
            .query(&[
                ("wait_end_of_query", if waits { "1" } else { "0" }),
                ("cancel_http_readonly_queries_on_client_close", "1"),
            ])
            .query(&query)
            .timeout(timeout)
            .body(body)
            .build()
            .map_err(unreachable)?;
        if request.url().as_str().len() > MAX_URL {
            return Err(Error::TooLarge);
        }
        Ok(request)
    }
}

/// Parameters are read as tab-separated text.
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recordings, logs and AI traces asked for more, and only failed on a server
    /// that was installed as we say.
    #[test]
    fn reading_never_asks_for_more_than_the_user_may() {
        let lowered = |name: &str, value: &str| {
            let mut query = [(name.to_owned(), value.to_owned())];
            lower(&mut query);
            query[0].1.clone()
        };
        assert_eq!(lowered("max_threads", "4"), "2");
        assert_eq!(lowered("max_threads", "1"), "1");
        assert_eq!(lowered("max_execution_time", "7200"), "300");
        assert_eq!(lowered("max_memory_usage", "1500000000"), "1073741824");
        assert_eq!(lowered("max_rows_to_read", "7200"), "7200");
        assert_eq!(lowered("param_max_threads", "4"), "4");
    }

    #[test]
    fn a_strict_client_refuses_what_a_server_would() {
        let asked = |value: &str| beyond(&[("max_threads".into(), value.into())]).is_some();
        assert!(!asked("2"));
        for refused in ["0", "4", "many"] {
            assert!(asked(refused), "{refused}");
        }
    }

    #[test]
    fn only_the_client_of_our_own_server_lowers() {
        let config = Config {
            url: "http://127.0.0.1:1".into(),
            database: "d".into(),
            user: "u".into(),
            password: Hidden(String::new()),
            read_only: true,
        };
        let client = ClickHouse::new(config).unwrap();
        for (client, threads) in [(client.clone(), "4"), (client.limited(), "2")] {
            let query = client.statement("SELECT 1").setting("max_threads", 4).query;
            let request = client.request(query, "".into(), Duration::from_secs(1), true);
            let url = request.unwrap().url().to_string();
            assert!(url.contains(&format!("max_threads={threads}&")), "{url}");
            assert!(url.contains("readonly=2"), "{url}");
        }
    }

    #[test]
    fn the_limits_are_those_of_the_compose_file() {
        let file = include_str!("../../../deploy/compose.yml");
        let (_, file) = file.split_once("<constraints>").unwrap();
        let (constraints, _) = file.split_once("</constraints>").unwrap();
        for (name, limit) in READ_LIMITS {
            let line = format!("<{name}><min>1</min><max>{limit}</max></{name}>");
            assert!(constraints.contains(&line), "{name}");
        }
        assert_eq!(constraints.matches("<max>").count(), READ_LIMITS.len());
    }
}
