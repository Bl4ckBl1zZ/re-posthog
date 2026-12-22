//! Background jobs.

use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgConnection;
use tokio_util::sync::CancellationToken;

use crate::context::Context;
use crate::error::ApiError;

#[derive(Debug, Clone, PartialEq)]
pub struct NewJob {
    pub kind: &'static str,
    pub payload: Value,
    /// If a waiting job of this kind has the same key, no job is added. Two jobs
    /// with the same key never run together, and they must do the same work: if one
    /// has to be retried while another waits, only the waiting one goes on.
    ///
    /// Shown to instance admins: use ids, not customer data. The key `schedule` is
    /// reserved for the jobs of [`JobHandler::every`].
    pub unique_key: Option<String>,
    pub run_at: Option<DateTime<Utc>>,
    pub max_attempts: u32,
}

impl NewJob {
    pub fn new(kind: &'static str, payload: Value) -> Self {
        Self {
            kind,
            payload,
            unique_key: None,
            run_at: None,
            max_attempts: 10,
        }
    }
}

#[async_trait]
pub trait JobQueue: Send + Sync {
    async fn enqueue(&self, job: NewJob) -> Result<(), ApiError>;

    /// The same in the caller's transaction: the job exists only if it commits.
    async fn enqueue_in(&self, transaction: &mut PgConnection, job: NewJob)
    -> Result<(), ApiError>;
}

/// The text is stored in `jobs.last_error` for a month and shown to instance admins,
/// as is the text of a panic. Never put customer data, tokens or whole responses in
/// it: name what failed, and ids.
#[derive(Debug, thiserror::Error)]
pub enum JobError {
    /// Tried again later, up to `max_attempts`.
    #[error("{0}")]
    Retry(String),
    /// Trying again cannot help.
    #[error("{0}")]
    Fatal(String),
}

/// A job can run more than once, for example after a crash, so running it again
/// must be harmless.
///
/// There is no limit on how long a job runs: one that hangs keeps its place until the
/// process ends. Set timeouts on everything it waits for.
#[async_trait]
pub trait JobHandler: Send + Sync {
    fn kind(&self) -> &'static str;

    /// How often to run it with an empty payload. `None`: only when enqueued.
    fn every(&self) -> Option<Duration> {
        None
    }

    /// How many of this kind one process runs at the same time. Give heavy jobs 1.
    /// At least 1. The worker's limit for all kinds also applies.
    fn max_parallel(&self) -> usize {
        4
    }

    /// Long jobs watch `stop` and return `Retry` when it is cancelled.
    async fn run(
        &self,
        context: &Context,
        payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError>;
}
