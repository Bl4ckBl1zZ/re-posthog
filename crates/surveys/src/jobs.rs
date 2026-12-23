//! Ends surveys that have enough answers or no more repeats, and starts the next repeat.

use std::collections::HashMap;
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler};
use app_core::teams::Team;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::change::{SurveyChange, committed, update};
use crate::pace::Pace;
use crate::record::{Survey, select};
use crate::results::{self, Window};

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
             AND (s.responses_limit IS NOT NULL OR s.schedule = 'recurring' \
               OR s.response_sampling_limit IS NOT NULL) ORDER BY s.team_id"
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
        false => results::counts(context, id, Some(&limited), &Window::default()).await?,
    };
    let now = Utc::now();
    // One that fails does not hold up the others.
    let mut failed = None;
    for survey in surveys {
        let answers = counts.get(&survey.id).copied().unwrap_or(0);
        if let Err(error) = one(context, &team, survey, answers, now).await {
            tracing::warn!(%error, team = id.0, survey = %survey.id, "a survey cannot be updated");
            failed = Some(error);
        }
    }
    failed.map_or(Ok(()), Err)
}

async fn one(
    context: &Context,
    team: &Team,
    survey: &Survey,
    answers: i64,
    now: DateTime<Utc>,
) -> Result<(), ApiError> {
    keep_pace(context, team, survey, now).await?;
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
        return Ok(());
    }
    let mut transaction = context.postgres.begin().await?;
    match update(&mut transaction, context, team, None, survey.id, change).await {
        Ok(_) => {
            transaction.commit().await?;
            committed(team).await;
        }
        // Deleted since.
        Err(ApiError::NotFound) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// Stops for the rest of the day when there are enough responses, and goes on after a
/// change of the limit. SDKs that have the survey already still show it for some minutes.
async fn keep_pace(
    context: &Context,
    team: &Team,
    survey: &Survey,
    now: DateTime<Utc>,
) -> Result<(), ApiError> {
    let Some(today) = Pace::of(survey).and_then(|pace| pace.at(now)) else {
        return Ok(());
    };
    if survey.paused_until.is_some_and(|until| until > now) {
        return Ok(());
    }
    let window = Window {
        from: Some(today.since),
        ..Window::default()
    };
    let counts = results::counts(context, team.id, Some(&[survey.id]), &window).await?;
    if counts.get(&survey.id).copied().unwrap_or(0) < today.enough {
        return Ok(());
    }
    // Only if nobody has changed the limit since.
    let pause = "UPDATE surveys SET paused_until = $3 WHERE team_id = $1 AND id = $2 \
                 AND response_sampling_limit = $4 AND response_sampling_start_date = $5";
    sqlx::query(pause)
        .bind(team.id)
        .bind(survey.id)
        .bind(today.next_day)
        .bind(survey.response_sampling_limit)
        .bind(survey.response_sampling_start_date)
        .execute(&context.postgres)
        .await?;
    app_flags::surveys::changed(team.id).await;
    Ok(())
}
