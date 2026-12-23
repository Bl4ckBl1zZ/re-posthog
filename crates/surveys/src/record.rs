//! A survey as it is stored, and as the API shows it.

use app_core::activity::{self, Entry};
use app_core::error::ApiError;
use app_core::ids::{TeamId, UserId};
use app_core::teams::Team;
use app_flags::surveys;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::pace::Pace;

macro_rules! flag_json {
    ($id:literal) => {
        concat!(
            "(SELECT jsonb_build_object('id', f.id, 'team_id', f.team_id, 'name', f.name, ",
            "'key', f.key, 'filters', f.filters - 'payloads', 'active', f.active, ",
            "'deleted', f.deleted_at IS NOT NULL, 'version', f.version, ",
            "'ensure_experience_continuity', f.ensure_experience_continuity) ",
            "FROM feature_flags f WHERE f.id = ",
            $id,
            ")"
        )
    };
}

/// Everything of the surveys `s`.
macro_rules! select {
    ($rest:literal) => {
        concat!(
            "SELECT s.*, ",
            app_flags::survey_actions!(),
            " AS actions, ",
            crate::record::flag_json!("s.linked_flag_id"),
            " AS linked_flag, ",
            crate::record::flag_json!("s.targeting_flag_id"),
            " AS targeting_flag, ",
            crate::record::flag_json!("s.internal_targeting_flag_id"),
            " AS internal_targeting_flag, ",
            "(SELECT jsonb_build_object('id', u.id, 'uuid', u.uuid, 'distinct_id', u.uuid, ",
            "'first_name', u.name, 'last_name', '', 'email', u.email) ",
            "FROM users u WHERE u.id = s.created_by) AS created_by_user ",
            "FROM surveys s ",
            $rest
        )
    };
}
pub(crate) use {flag_json, select};

/// A survey, in the format of PostHog's API.
#[derive(Debug, Clone, sqlx::FromRow, Serialize, ToSchema)]
pub struct Survey {
    pub id: Uuid,
    #[serde(skip)]
    pub team_id: i64,
    pub name: String,
    /// Notes for the team. SDKs never get them.
    pub description: String,
    /// `popover`, `widget`, `api`, or `external_survey` for a page of its own.
    #[sqlx(rename = "type")]
    pub r#type: String,
    #[schema(value_type = Option<Vec<Object>>)]
    pub questions: Option<Value>,
    #[schema(value_type = Option<Object>)]
    pub conditions: Option<Value>,
    #[schema(value_type = Option<Object>)]
    pub appearance: Option<Value>,
    #[schema(value_type = Option<Object>)]
    pub translations: Option<Value>,
    pub base_language: String,
    #[schema(value_type = Option<Object>)]
    pub form_content: Option<Value>,
    pub linked_flag_id: Option<i64>,
    #[schema(value_type = Option<Object>)]
    pub linked_flag: Option<Value>,
    #[serde(skip)]
    pub targeting_flag_id: Option<i64>,
    /// Who can see it. Belongs to the survey.
    #[schema(value_type = Option<Object>)]
    pub targeting_flag: Option<Value>,
    #[serde(skip)]
    pub internal_targeting_flag_id: Option<i64>,
    /// Leaves out who has answered or dismissed it.
    #[schema(value_type = Option<Object>)]
    pub internal_targeting_flag: Option<Value>,
    pub linked_insight_id: Option<i64>,
    /// `once`, `recurring` or `always`.
    pub schedule: Option<String>,
    pub iteration_count: Option<i32>,
    pub iteration_frequency_days: Option<i32>,
    pub repeat_until_stopped: bool,
    pub current_iteration: Option<i32>,
    pub current_iteration_start_date: Option<DateTime<Utc>>,
    pub enable_partial_responses: Option<bool>,
    /// It stops after so many answers.
    pub responses_limit: Option<i32>,
    /// It gets `response_sampling_limit` responses in each interval, spread over its days.
    pub response_sampling_start_date: Option<DateTime<Utc>>,
    /// `day`, `week` or `month`.
    pub response_sampling_interval_type: Option<String>,
    pub response_sampling_interval: Option<i32>,
    pub response_sampling_limit: Option<i32>,
    /// The day has enough responses.
    pub paused_until: Option<DateTime<Utc>>,
    /// Whether other sites may show its page inside theirs.
    pub enable_iframe_embedding: bool,
    pub start_date: Option<DateTime<Utc>>,
    pub end_date: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub resumed_at: Option<DateTime<Utc>>,
    pub archived: bool,
    #[serde(skip)]
    pub created_by: Option<i64>,
    #[serde(rename = "created_by")]
    #[schema(value_type = Option<Object>)]
    pub created_by_user: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(skip)]
    pub actions: Option<Value>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SurveyView {
    #[serde(flatten)]
    survey: Survey,
    /// The keys of its flags, as `{key, value}`.
    #[schema(value_type = Vec<Object>)]
    feature_flag_keys: Value,
    iteration_start_dates: Vec<DateTime<Utc>>,
    /// The plan of the first interval, as JSON in a text.
    response_sampling_daily_limits: Option<String>,
    user_access_level: &'static str,
}

impl Survey {
    pub fn is_running(&self) -> bool {
        self.start_date.is_some() && self.end_date.is_none() && !self.archived
    }

    pub fn questions(&self) -> &[Value] {
        let questions = self.questions.as_ref().and_then(Value::as_array);
        questions.map_or(&[], Vec::as_slice)
    }

    /// How often it repeats, and until which iteration.
    fn repeats(&self) -> Option<(Duration, i64)> {
        let days = self.iteration_frequency_days.filter(|days| *days > 0)?;
        let last = match (self.repeat_until_stopped, self.iteration_count) {
            (true, _) => i64::MAX,
            (false, Some(count)) if count > 0 => count.into(),
            _ => return None,
        };
        Some((Duration::days(days.into()), last))
    }

    /// Sets the iteration that `now` is in.
    pub fn update_iteration(&mut self, now: DateTime<Utc>) {
        // PostHog has surveys with repeats that do not repeat. What people answered is
        // stored with the number, so it stays.
        if self.schedule.as_deref() != Some("recurring") && self.iteration_count.is_some() {
            return;
        }
        (self.current_iteration, self.current_iteration_start_date) = (None, None);
        if let (Some((every, last)), Some(start)) = (self.repeats(), self.start_date) {
            let passed = (now - start).num_seconds().max(0) / every.num_seconds();
            let passed = passed.min(last - 1);
            self.current_iteration = i32::try_from(passed + 1).ok();
            self.current_iteration_start_date =
                Some(start + Duration::seconds(passed * every.num_seconds()));
        }
    }

    /// The end of its last iteration.
    pub fn final_end(&self) -> Option<DateTime<Utc>> {
        let (every, last) = self.repeats().filter(|(_, last)| *last != i64::MAX)?;
        Some(self.start_date? + Duration::seconds(every.num_seconds() * last))
    }

    fn iteration_starts(&self) -> Vec<DateTime<Utc>> {
        let (Some((every, last)), Some(start)) = (self.repeats(), self.start_date) else {
            return vec![];
        };
        let start_of = |index| start + Duration::seconds(every.num_seconds() * index);
        match last {
            i64::MAX => {
                let current = i64::from(self.current_iteration.unwrap_or(1));
                vec![start_of(current - 1), start_of(current)]
            }
            last => (0..last).map(start_of).collect(),
        }
    }

    pub fn show(mut self) -> SurveyView {
        let key = |flag: &Option<Value>| flag.as_ref().map(|flag| flag["key"].clone());
        let feature_flag_keys = json!([
            {"key": "linked_flag_key", "value": key(&self.linked_flag)},
            {"key": "targeting_flag_key", "value": key(&self.targeting_flag)},
            {"key": "internal_targeting_flag_key", "value": key(&self.internal_targeting_flag)},
            {"key": "internal_response_sampling_flag_key", "value": null},
        ]);
        self.conditions = surveys::with_actions(self.conditions.take(), self.actions.take());
        self.appearance = self.appearance.take().map(surveys::appearance);
        SurveyView {
            iteration_start_dates: self.iteration_starts(),
            response_sampling_daily_limits: Pace::of(&self).map(|pace| pace.daily_limits()),
            survey: self,
            feature_flag_keys,
            user_access_level: "editor",
        }
    }
}

pub async fn find(
    connection: &mut PgConnection,
    team: TeamId,
    id: Uuid,
) -> Result<Survey, ApiError> {
    let survey = sqlx::query_as(select!("WHERE s.team_id = $1 AND s.id = $2"))
        .bind(team)
        .bind(id)
        .fetch_optional(connection)
        .await?;
    survey.ok_or(ApiError::NotFound)
}

/// Only names of fields are logged. The texts can hold anything.
pub async fn log(
    connection: &mut PgConnection,
    team: &Team,
    user: Option<UserId>,
    survey: &Survey,
    action: &str,
    changed: &[&str],
) -> Result<(), ApiError> {
    let changed = changed
        .iter()
        .map(|field| json!({"type": "Survey", "action": "changed", "field": field}));
    let entry = Entry {
        organization: team.organization_id,
        team: Some(team.id),
        user,
        scope: "Survey",
        item: &survey.id.to_string(),
        action,
        detail: json!({"name": survey.name, "changes": changed.collect::<Vec<_>>()}),
    };
    Ok(activity::record(connection, entry).await?)
}
