//! Ends surveys that have enough answers or no more repeats, and starts the next repeat.

use std::collections::HashMap;
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler};
use async_trait::async_trait;
use chrono::Utc;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::change::{SurveyChange, committed, update};
use crate::record::{Survey, select};
use crate::results;

pub struct Upkeep;

#[async_trait]
impl JobHandler for Upkeep {
    fn kind(&self) -> &'static str {
        "survey_upkeep"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(120))
    }

    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        let retry = |error: ApiError| JobError::Retry(error.to_string());
        let running: Vec<Survey> = sqlx::query_as(select!(
            "WHERE s.start_date IS NOT NULL AND s.end_date IS NULL AND NOT s.archived \
             AND (s.responses_limit IS NOT NULL OR s.schedule = 'recurring') ORDER BY s.team_id"
        ))
        .fetch_all(&context.postgres)
        .await
        .map_err(|error| retry(error.into()))?;
        let mut failed = 0;
        for surveys in running.chunk_by(|a, b| a.team_id == b.team_id) {
            if stop.is_cancelled() {
                return Err(JobError::Retry("stopped".into()));
            }
            if let Err(error) = team(context, surveys).await {
                tracing::warn!(%error, team = surveys[0].team_id, "surveys cannot be updated");
                failed += 1;
            }
        }
        match failed {
            0 => Ok(()),
            failed => Err(JobError::Retry(format!("{failed} projects failed"))),
        }
    }
}

async fn team(context: &Context, surveys: &[Survey]) -> Result<(), ApiError> {
    let id = TeamId(surveys[0].team_id);
    let Some(team) = context.teams.by_id(id).await? else {
        return Ok(());
    };
    let limited = surveys
        .iter()
        .filter(|survey| survey.responses_limit.is_some());
    let limited: Vec<_> = limited.map(|survey| survey.id).collect();
    let counts = match limited.is_empty() {
        true => HashMap::new(),
        false => results::counts(context, id, Some(&limited), &[]).await?,
    };
    let now = Utc::now();
    for survey in surveys {
        let answers = counts.get(&survey.id).copied().unwrap_or(0);
        let full = survey
            .responses_limit
            .is_some_and(|limit| answers >= i64::from(limit));
        // Somebody who continues it after its last repeat wants it to go on.
        let over = survey
            .final_end()
            .is_some_and(|end| end < now && survey.resumed_at.is_none_or(|resumed| resumed < end));
        let mut current = survey.clone();
        current.update_iteration(now);
        let change = SurveyChange {
            end_date: (full || over).then_some(Some(now)),
            // Or it would stop at once when somebody continues it.
            responses_limit: full.then_some(None),
            ..SurveyChange::default()
        };
        if !(full || over) && current.current_iteration == survey.current_iteration {
            continue;
        }
        let mut transaction = context.postgres.begin().await?;
        match update(&mut transaction, context, &team, None, survey.id, change).await {
            Ok(_) => {
                transaction.commit().await?;
                committed(&team).await;
            }
            // Deleted since.
            Err(ApiError::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
