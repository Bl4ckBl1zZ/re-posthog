//! Waiting for something that is away.

use std::error::Error;
use std::time::Duration;

use app_core::clickhouse;
use app_core::error::ApiError;
use app_core::log::LogError;

use crate::metrics::COUNTERS;

/// Doubles from one attempt to the next.
#[derive(Debug, Clone)]
pub struct Backoff {
    next: Duration,
    most: Duration,
}

impl Backoff {
    pub fn new(first: Duration, most: Duration) -> Self {
        Self { next: first, most }
    }

    /// Between half of the time and all of it, so that not all come back at once.
    pub fn delay(&mut self) -> Duration {
        let delay = self.next.mul_f64(rand::random_range(0.5..=1.0));
        self.next = (self.next * 2).min(self.most);
        delay
    }
}

/// What went wrong, in words that can be logged. The messages of databases and
/// parsers can quote what an event holds.
pub trait Cause {
    fn reason(&self) -> String;
}

impl Cause for ApiError {
    fn reason(&self) -> String {
        match self {
            Self::Internal(source) => inner_cause(&**source),
            Self::Invalid { code, .. } => format!("invalid: {code}"),
            Self::Conflict(_) => "conflict".into(),
            other => other.to_string(),
        }
    }
}

impl Cause for LogError {
    fn reason(&self) -> String {
        self.to_string()
    }
}

impl Cause for std::io::Error {
    fn reason(&self) -> String {
        match self.get_ref() {
            Some(inner) => format!("{}: {}", self.kind(), inner_cause(inner)),
            None => self.to_string(),
        }
    }
}

impl Cause for clickhouse::Error {
    fn reason(&self) -> String {
        match self {
            Self::Result(error) => json_cause(error),
            other => other.to_string(),
        }
    }
}

impl Cause for sqlx::Error {
    fn reason(&self) -> String {
        match self {
            Self::Database(error) => {
                let code = error.code();
                format!("SQLSTATE {}", code.as_deref().unwrap_or("unknown"))
            }
            Self::Io(error) => format!("no connection to the database: {}", error.kind()),
            Self::Tls(_) => "no encrypted connection to the database".into(),
            Self::PoolTimedOut | Self::PoolClosed | Self::WorkerCrashed | Self::RowNotFound => {
                self.to_string()
            }
            Self::Decode(_) | Self::ColumnDecode { .. } => "a value cannot be decoded".into(),
            Self::Encode(_) => "a value cannot be encoded".into(),
            _ => "database error".into(),
        }
    }
}

/// Where and what, but not the value.
pub fn json_cause(error: &serde_json::Error) -> String {
    let (line, column) = (error.line(), error.column());
    format!("JSON {:?} error at {line}:{column}", error.classify())
}

fn inner_cause(error: &(dyn Error + Send + Sync + 'static)) -> String {
    let mut next: Option<&(dyn Error + 'static)> = Some(error);
    while let Some(error) = next {
        if let Some(error) = error.downcast_ref::<sqlx::Error>() {
            return error.reason();
        }
        if let Some(error) = error.downcast_ref::<clickhouse::Error>() {
            return error.reason();
        }
        if let Some(error) = error.downcast_ref::<serde_json::Error>() {
            return json_cause(error);
        }
        next = error.source();
    }
    "internal error that is not from a database".into()
}

/// Does it until it works. The attempt gets its number, from 0. Errors here are
/// temporary: giving up would lose data.
pub async fn until_done<T, E: Cause>(
    step: &'static str,
    most: Duration,
    mut attempt: impl AsyncFnMut(u32) -> Result<T, E>,
) -> T {
    let mut backoff = Backoff::new((most / 100).min(Duration::from_millis(500)), most);
    let mut number = 0;
    loop {
        match attempt(number).await {
            Ok(value) => return value,
            Err(error) => {
                COUNTERS.error(step);
                let delay = backoff.delay();
                let cause = error.reason();
                tracing::warn!(step, cause, attempt = number, ?delay, "trying again");
                tokio::time::sleep(delay).await;
                number = number.saturating_add(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn causes_have_the_code_but_no_values() {
        let config = app_core::testing::context_with(vec![]).config;
        let postgres = sqlx::PgPool::connect(&config.database_url.0).await.unwrap();
        let error = sqlx::query("SELECT 'secret'::int")
            .execute(&postgres)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("secret"));
        assert_eq!(ApiError::from(error).reason(), "SQLSTATE 22P02");
        let error = serde_json::from_str::<u32>("\"secret\"").unwrap_err();
        assert!(error.to_string().contains("secret"));
        let cause = ApiError::internal(error).reason();
        assert_eq!(cause, "JSON Data error at 1:8");
        let detail = ApiError::invalid("a", "secret").reason();
        assert_eq!(detail, "invalid: invalid_input");
        let text = ApiError::internal("secret").reason();
        assert!(!text.contains("secret"));
    }
}
