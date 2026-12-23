//! Settings of a team that capture, ingestion, flags and queries need.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Map, Value};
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

/// As in PostHog, a person is called by the first of these that they have.
pub const PERSON_NAMES: [&str; 7] = [
    "email", "Email", "name", "Name", "username", "Username", "UserName",
];
/// Of a team's own list. Each one is looked for in every person that is shown.
const MOST_NAMES: usize = 20;

impl Team {
    /// The properties that a person is called by, those that count more first.
    pub fn person_names(&self) -> Vec<String> {
        let own = self.settings["person_display_name_properties"].as_array();
        let own = own.into_iter().flatten().filter_map(Value::as_str);
        let own = own.filter(|name| !name.trim().is_empty()).take(MOST_NAMES);
        let own: Vec<String> = own.map(str::to_owned).collect();
        match own.is_empty() {
            true => PERSON_NAMES.map(str::to_owned).to_vec(),
            false => own,
        }
    }
}

/// `names` are those of [`Team::person_names`].
pub fn name_of(names: &[String], properties: &Map<String, Value>) -> Option<String> {
    names.iter().find_map(|name| match properties.get(name)? {
        Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    })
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_a_person_is_called() {
        let mut team = crate::testing::team(1);
        let person = json!({"email": " ", "name": "Ann", "customer": 17, "plan": true});
        let person = person.as_object().unwrap();
        let mut called = |own: Value| {
            team.settings = json!({"person_display_name_properties": own});
            name_of(&team.person_names(), person)
        };
        assert_eq!(called(Value::Null).as_deref(), Some("Ann"));
        assert_eq!(called(json!([])).as_deref(), Some("Ann"));
        assert_eq!(
            called(json!(["plan", "customer", "name"])).as_deref(),
            Some("17")
        );
        assert_eq!(called(json!(["nothing"])), None);
        assert_eq!(called(json!("name")).as_deref(), Some("Ann"));
    }
}
