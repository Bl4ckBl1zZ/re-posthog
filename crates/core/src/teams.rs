//! Settings of a team that capture, ingestion, flags and queries need.

use std::sync::Arc;

use async_trait::async_trait;
use sqlx::PgExecutor;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ids::{ProjectId, TeamId};

#[derive(Debug, Clone)]
pub struct Team {
    pub id: TeamId,
    pub project_id: ProjectId,
    pub organization_id: Uuid,
    pub api_token: String,
    /// IANA name.
    pub timezone: String,
    pub week_starts_monday: bool,
    pub anonymize_ips: bool,
    /// Person filters use current properties, not those as of the event.
    pub person_properties_current: bool,
    pub person_processing_opt_out: bool,
    pub cookieless_enabled: bool,
    pub drop_events_older_than_seconds: Option<i64>,
    pub replay_enabled: bool,
    pub replay_retention_days: u32,
    pub test_account_filters: serde_json::Value,
    pub path_cleaning_filters: serde_json::Value,
    pub app_urls: Vec<String>,
    /// Keys and values are those of the columns of PostHog's `posthog_team`.
    pub settings: serde_json::Value,
}

/// Cached, so it can be called for every event. Changes show within seconds.
#[async_trait]
pub trait TeamDirectory: Send + Sync {
    /// `None` means that no team has this token. An error means that it is not
    /// known now: the caller tries again and drops nothing.
    async fn by_token(&self, token: &str) -> Result<Option<Arc<Team>>, ApiError>;

    /// For what was accepted already: also finds a team that someone deleted, as long as
    /// that can be cancelled. Its data goes with the rest if it is not.
    async fn by_token_to_store(&self, token: &str) -> Result<Option<Arc<Team>>, ApiError> {
        self.by_token(token).await
    }

    async fn by_id(&self, id: TeamId) -> Result<Option<Arc<Team>>, ApiError>;

    /// After a change to these teams in this process, which then shows at once. Others
    /// see it within seconds.
    async fn forget(&self, _teams: &[TeamId]) {}
}

/// Whether the organisation of a team lets people without an account open links. A link
/// that exists stays, and does not open while this is off.
pub async fn check_public_links(db: impl PgExecutor<'_>, team: TeamId) -> Result<(), ApiError> {
    let allowed = "SELECT EXISTS (SELECT FROM public_teams WHERE id = $1)";
    let allowed: bool = sqlx::query_scalar(allowed).bind(team).fetch_one(db).await?;
    if allowed {
        return Ok(());
    }
    Err(ApiError::Refused(
        "Public links are turned off in the settings of this organization.",
    ))
}
