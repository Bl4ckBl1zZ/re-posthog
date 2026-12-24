//! Destinations in Postgres.

use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::NewJob;
use app_core::secrets::Secrets;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Destination {
    pub id: Uuid,
    pub team_id: TeamId,
    pub name: String,
    pub description: String,
    pub template_id: String,
    pub inputs: Value,
    pub secret_inputs: Option<String>,
    pub filters: Value,
    /// See [`Masking`](crate::mask::Masking). `None`: it runs for each event.
    pub masking: Option<Value>,
    /// A list of [`Mapping`].
    pub mappings: Value,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
    /// Why one that was moved from PostHog is off, and what to do.
    pub moved_note: Option<String>,
    pub failures: i32,
    pub failing_since: Option<DateTime<Utc>>,
    /// The other side asked for it.
    pub paused_until: Option<DateTime<Utc>>,
    /// `id`, `first_name` and `email`.
    pub created_by: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub const COLUMNS: &str = "id, team_id, name, description, template_id, inputs, secret_inputs, \
    filters, masking, mappings, enabled, disabled_reason, moved_note, failures, failing_since, paused_until, \
    (SELECT jsonb_build_object('id', u.id, 'first_name', u.name, 'email', u.email) \
        FROM users u WHERE u.id = destinations.created_by) AS created_by, \
    created_at, updated_at";

/// Another content for some of the events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Mapping {
    /// Which of the events that the destination is for: `events`, `actions`, `properties` and
    /// `filter_test_accounts`, as in the filters of the destination.
    #[serde(default)]
    #[schema(value_type = Object)]
    pub filters: Map<String, Value>,
    /// In place of those of the destination. What is absent stays the same, and null is empty.
    /// Not the address, and nothing that is secret.
    #[schema(value_type = Object)]
    pub inputs: Map<String, Value>,
}

/// Those in the column of a destination. The error is for people: without them, events would be
/// sent with the content that is for others.
pub fn mappings(stored: &Value) -> Result<Vec<Mapping>, String> {
    serde_json::from_value(stored.clone()).map_err(|error| {
        format!("The contents for some of the events cannot be read. Save them again. {error}")
    })
}

fn purpose(id: Uuid) -> String {
    format!("destination:{id}")
}

pub fn seal(secrets: &Secrets, id: Uuid, inputs: &Map<String, Value>) -> Option<String> {
    let text = (!inputs.is_empty()).then(|| Value::from(inputs.clone()).to_string());
    text.map(|text| secrets.seal_text(&purpose(id), &text))
}

impl Destination {
    pub fn secrets(&self, secrets: &Secrets) -> Result<Map<String, Value>, String> {
        let Some(sealed) = &self.secret_inputs else {
            return Ok(Map::new());
        };
        let text = secrets.open_text(&purpose(self.id), sealed).ok();
        let inputs = text.and_then(|text| serde_json::from_str(&text).ok());
        inputs.ok_or_else(|| {
            "The secret inputs cannot be read, because SECRET_KEY changed. Enter them again.".into()
        })
    }

    /// Those of the form and the secret ones.
    pub fn all_inputs(&self, secrets: &Secrets) -> Result<Map<String, Value>, String> {
        let mut inputs = self.inputs.as_object().cloned().unwrap_or_default();
        inputs.extend(self.secrets(secrets)?);
        Ok(inputs)
    }
}

pub const DELIVER: &str = "destinations.deliver";

/// Sends what waits for this destination.
pub fn deliver_job(id: Uuid, run_at: Option<DateTime<Utc>>) -> NewJob {
    NewJob {
        unique_key: Some(id.to_string()),
        run_at,
        ..NewJob::new(DELIVER, json!({"destination": id}))
    }
}

/// Stops it until somebody switches it on again. What waits is kept.
pub async fn switch_off(postgres: &sqlx::PgPool, id: Uuid, reason: &str) -> Result<(), ApiError> {
    sqlx::query(
        "UPDATE destinations SET enabled = false, disabled_reason = $2, updated_at = now()
         WHERE id = $1 AND enabled",
    )
    .bind(id)
    .bind(reason)
    .execute(postgres)
    .await?;
    tracing::warn!(destination = %id, "a destination was switched off");
    Ok(())
}
