//! What the jobs that change stored events share.

use std::time::Duration;

use app_core::clickhouse;
use app_core::context::Context;
use app_core::jobs::JobError;
use app_core::log::{Consumer, LogError, Stream};
use serde::Deserialize;
use tokio_util::sync::CancellationToken;

use crate::outbox;

/// One statement on many events of a small machine takes long.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(3 * 3600);

impl From<outbox::Error> for Retry {
    fn from(error: outbox::Error) -> Self {
        Self(JobError::Retry(error.to_string()))
    }
}

/// Everything that goes wrong in these jobs is tried again.
pub(crate) struct Retry(pub(crate) JobError);

impl From<sqlx::Error> for Retry {
    fn from(error: sqlx::Error) -> Self {
        Self(JobError::Retry(format!("Postgres: {error}")))
    }
}

impl From<clickhouse::Error> for Retry {
    fn from(error: clickhouse::Error) -> Self {
        Self(JobError::Retry(error.to_string()))
    }
}

impl From<&str> for Retry {
    fn from(error: &str) -> Self {
        Self(JobError::Retry(error.into()))
    }
}

/// Waits until every event whose person was decided before this call is stored.
/// Without that, a job would miss the events that are on their way.
pub(crate) async fn settle(context: &Context, stop: &CancellationToken) -> Result<(), Retry> {
    outbox::flush(&context.postgres, &context.clickhouse).await?;
    let position = || context.log.position(Stream::Events, Consumer::Ingest);
    let target = match position().await {
        Ok(position) => position.prepared,
        // Nothing has ever been ingested.
        Err(LogError::NotRegistered) => None,
        Err(_) => return Err("the event log cannot be read".into()),
    };
    let Some(target) = target else {
        return Ok(());
    };
    for _ in 0..60 {
        match position().await {
            Ok(position) if position.committed >= target => return Ok(()),
            Ok(_) => {}
            Err(_) => return Err("the event log cannot be read".into()),
        }
        tokio::select! {
            () = stop.cancelled() => return Err("stopped".into()),
            () = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
    Err("events are waiting to be stored".into())
}

/// Splits values so that each part fits in the parameters of one statement, also
/// when every byte of them is escaped.
pub(crate) fn parts<T>(values: Vec<T>, text: impl Fn(&T) -> &str) -> Vec<Vec<T>> {
    const MAX: usize = 45_000;
    let mut parts = vec![];
    let mut size = MAX;
    for value in values {
        let text = text(&value);
        let escaped = text.bytes().map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => 1,
            b'\\' | b'\'' => 6,
            _ => 3,
        });
        // Quotes and a comma, and the uuid that some statements send with it.
        let own = escaped.sum::<usize>() + 9 + 45;
        if size + own > MAX || parts.is_empty() {
            parts.push(vec![]);
            size = 0;
        }
        size += own;
        if let Some(part) = parts.last_mut() {
            part.push(value);
        }
    }
    parts
}

/// The month of an event in the partition key of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(transparent)]
pub(crate) struct Month(pub(crate) u32);

pub(crate) const MONTH: &str = "toYYYYMM(least(greatest(timestamp, \
    toDateTime64('2010-01-01', 6, 'UTC')), toDateTime64('2040-01-01', 6, 'UTC')))";
