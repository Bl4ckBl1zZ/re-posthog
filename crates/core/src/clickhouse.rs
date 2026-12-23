//! Small ClickHouse client over HTTP.

use std::fmt;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use serde::de::DeserializeOwned;

use crate::config::Hidden;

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
            Self::Unreachable(_) => true,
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

/// What fits in a URL, with some room for settings.
const MAX_URL: usize = 64_000;

#[derive(Clone)]
pub struct ClickHouse {
    http: reqwest::Client,
    config: Config,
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
        Ok(Self { http, config })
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
        let (query, sql) = (self.query, self.sql.into());
        let mut response = self.client.open(query, sql, self.timeout).await?;
        match (exception_code(&response), response.status().is_success()) {
            (None, true) => Ok(Answer(response)),
            (code, _) => {
                let mut body = BytesMut::new();
                while let Some(part) = response.chunk().await.map_err(unreachable)? {
                    body.extend_from_slice(&part);
                }
                Err(failure(code, &body))
            }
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

/// The URL has the parameters, which must not reach the logs.
fn unreachable(error: reqwest::Error) -> Error {
    Error::Unreachable(error.without_url().to_string())
}

fn exception_code(response: &reqwest::Response) -> Option<u32> {
    let code = response.headers().get("X-ClickHouse-Exception-Code")?;
    code.to_str().ok()?.parse().ok()
}

fn failure(code: Option<u32>, body: &[u8]) -> Error {
    let message = String::from_utf8_lossy(body);
    match code {
        Some(code) => Error::Rejected {
            code,
            message: message.trim().to_owned(),
        },
        None => Error::Unreachable(message.into()),
    }
}

impl ClickHouse {
    async fn send(
        &self,
        query: Vec<(String, String)>,
        body: reqwest::Body,
        timeout: Duration,
        max_answer: u64,
    ) -> Result<Bytes, Error> {
        let mut response = self.open(query, body, timeout).await?;
        let code = exception_code(&response);
        let ok = response.status().is_success();
        let mut body = BytesMut::new();
        while let Some(part) = response.chunk().await.map_err(unreachable)? {
            if (body.len() + part.len()) as u64 > max_answer {
                let message = "the answer is too long".to_owned();
                return Err(Error::Rejected { code: 396, message });
            }
            body.extend_from_slice(&part);
        }
        match code {
            None if ok => Ok(body.freeze()),
            code => Err(failure(code, &body)),
        }
    }

    async fn open(
        &self,
        mut query: Vec<(String, String)>,
        body: reqwest::Body,
        timeout: Duration,
    ) -> Result<reqwest::Response, Error> {
        if !query.iter().any(|(name, _)| name == "max_execution_time") {
            let seconds = timeout.as_secs().max(1).to_string();
            query.push(("max_execution_time".into(), seconds));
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
            // Without this, an error after the first rows comes with status 200.
            .query(&[
                ("wait_end_of_query", "1"),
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
        self.http.execute(request).await.map_err(unreachable)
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
