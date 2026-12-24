//! When an issue counts as spiking.

use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use uuid::Uuid;

use super::{Body, READ, WRITE, read_body, record};
use crate::spikes::Settings;

#[derive(Debug, Serialize, ToSchema)]
pub struct SpikeSettings {
    /// Times the usual number in five minutes.
    multiplier: i32,
    /// Fewer in five minutes are never a spike.
    threshold: i32,
    /// Time without another message about the same issue.
    snooze_duration_minutes: i32,
}

impl From<Settings> for SpikeSettings {
    fn from(settings: Settings) -> Self {
        Self {
            multiplier: settings.multiplier,
            threshold: settings.threshold,
            snooze_duration_minutes: settings.snooze_minutes,
        }
    }
}

/// What is missing stays as it is.
#[derive(Debug, Deserialize, ToSchema)]
pub struct SpikeChange {
    /// 1 to 1000
    multiplier: Option<i32>,
    /// 1 to 1,000,000
    threshold: Option<i32>,
    /// 5 to 10,080
    snooze_duration_minutes: Option<i32>,
}

async fn load(db: impl sqlx::PgExecutor<'_>, team: TeamId) -> sqlx::Result<Settings> {
    let settings = sqlx::query_as(
        "SELECT multiplier, threshold, snooze_minutes FROM error_spike_settings \
         WHERE team_id = $1",
    );
    let settings = settings.bind(team).fetch_optional(db).await?;
    Ok(settings.unwrap_or_default())
}

/// Shows when an issue counts as spiking.
#[utoipa::path(get, path = "/api/projects/{team_id}/error_tracking/spike_detection_config",
    operation_id = "getErrorSpikeSettings", tag = "error_tracking",
    params(("team_id" = i64, Path)),
    responses((status = 200, body = SpikeSettings), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
) -> Result<Json<SpikeSettings>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    Ok(Json(load(&context.postgres, team).await?.into()))
}

/// Changes when an issue counts as spiking.
#[utoipa::path(patch, path = "/api/projects/{team_id}/error_tracking/spike_detection_config",
    operation_id = "updateErrorSpikeSettings", tag = "error_tracking",
    params(("team_id" = i64, Path)), request_body = SpikeChange,
    responses((status = 200, body = SpikeSettings), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn update(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Body<SpikeChange>,
) -> Result<Json<SpikeSettings>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let team = access.team.id;
    let change = read_body(body)?;
    let mut transaction = context.postgres.begin().await?;
    let old = load(&mut *transaction, team).await?;
    let new = Settings {
        multiplier: change.multiplier.unwrap_or(old.multiplier),
        threshold: change.threshold.unwrap_or(old.threshold),
        snooze_minutes: change.snooze_duration_minutes.unwrap_or(old.snooze_minutes),
    };
    for (name, value, most, least) in [
        ("multiplier", new.multiplier, 1000, 1),
        ("threshold", new.threshold, 1_000_000, 1),
        ("snooze_duration_minutes", new.snooze_minutes, 10_080, 5),
    ] {
        if !(least..=most).contains(&value) {
            return Err(ApiError::invalid(name, format!("From {least} to {most}.")));
        }
    }
    if new != old {
        sqlx::query(
            "INSERT INTO error_spike_settings (team_id, multiplier, threshold, snooze_minutes) \
             VALUES ($1, $2, $3, $4) ON CONFLICT (team_id) DO UPDATE SET \
                 multiplier = excluded.multiplier, threshold = excluded.threshold, \
                 snooze_minutes = excluded.snooze_minutes",
        )
        .bind(team)
        .bind(new.multiplier)
        .bind(new.threshold)
        .bind(new.snooze_minutes)
        .execute(&mut *transaction)
        .await?;
        let item = ("ErrorTrackingSpikeSettings", "");
        record(&mut transaction, &access, item, "updated", json!({})).await?;
    }
    transaction.commit().await?;
    Ok(Json(new.into()))
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct SpikeEvent {
    id: Uuid,
    issue_id: Uuid,
    issue_name: String,
    detected_at: DateTime<Utc>,
    /// The usual number in five minutes.
    computed_baseline: f64,
    /// The number in the five minutes of the spike.
    current_bucket_value: i64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SpikeEventList {
    /// The newest first, at most 50.
    results: Vec<SpikeEvent>,
}

/// Lists the last spikes.
#[utoipa::path(get, path = "/api/projects/{team_id}/error_tracking/spike_events",
    operation_id = "listErrorSpikeEvents", tag = "error_tracking",
    params(("team_id" = i64, Path)),
    responses((status = 200, body = SpikeEventList), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn events(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
) -> Result<Json<SpikeEventList>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    let results = sqlx::query_as(
        "SELECT s.id, s.issue_id, i.name AS issue_name, s.detected_at, \
             s.baseline AS computed_baseline, s.current AS current_bucket_value \
         FROM error_spike_events s JOIN error_issues i ON i.id = s.issue_id \
         WHERE s.team_id = $1 ORDER BY s.detected_at DESC, s.id LIMIT 50",
    )
    .bind(team)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(SpikeEventList { results }))
}
