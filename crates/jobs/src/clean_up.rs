use std::time::Duration;

use app_core::context::Context;
use app_core::jobs::{JobError, JobHandler};
use async_trait::async_trait;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::store::{self, JobState};

const DAY: Duration = Duration::from_hours(24);

/// Deletes finished jobs after a week, and failed ones after a month.
pub(crate) struct CleanUp;

#[async_trait]
impl JobHandler for CleanUp {
    fn kind(&self) -> &'static str {
        "jobs.clean_up"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_hours(1))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        for (state, age) in [(JobState::Done, 7 * DAY), (JobState::Failed, 30 * DAY)] {
            loop {
                if stop.is_cancelled() {
                    return Err(JobError::Retry("stopped".into()));
                }
                let more = store::clean_up(&context.postgres, state, age).await;
                if !more.map_err(|error| JobError::Retry(error.to_string()))? {
                    break;
                }
            }
        }
        Ok(())
    }
}
