//! Creates and changes surveys, together with the flags that say who sees them.

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::UserId;
use app_core::teams::Team;
use app_flags::edit::{self, FlagChange};
use app_flags::surveys::FLAG_PREFIX;
use chrono::{DateTime, Datelike, Utc};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, Row};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::check;
use crate::record::{self, Survey, find};

/// As in PostHog.
const MAX_ITERATIONS: i32 = 500;
const MAX_DAYS: i32 = 365;

/// Tells null from absent.
fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<Option<T>, D::Error> {
    T::deserialize(from).map(Some)
}

/// What to change. What is absent stays as it is.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct SurveyChange {
    pub name: Option<String>,
    /// Notes for the team. SDKs never get them.
    pub description: Option<String>,
    /// `popover`, `widget`, `api`, or `external_survey` for a page of its own.
    pub r#type: Option<String>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Vec<Object>>)]
    pub questions: Option<Option<Value>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Object>)]
    pub conditions: Option<Option<Value>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Object>)]
    pub appearance: Option<Option<Value>>,
    /// Texts of the whole survey by language. Those of questions are in the questions.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Object>)]
    pub translations: Option<Option<Value>>,
    pub base_language: Option<String>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Object>)]
    pub form_content: Option<Option<Value>>,
    /// Only who has this flag sees the survey.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<i64>)]
    pub linked_flag_id: Option<Option<i64>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<i64>)]
    pub linked_insight_id: Option<Option<i64>>,
    /// Who can see the survey, as the filters of a feature flag.
    #[schema(value_type = Option<Object>)]
    pub targeting_flag_filters: Option<Map<String, Value>>,
    pub remove_targeting_flag: Option<bool>,
    /// The flag it has already. Others cannot be taken.
    pub targeting_flag_id: Option<i64>,
    /// `once`, `recurring` or `always`.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    pub schedule: Option<Option<String>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<i32>)]
    pub iteration_count: Option<Option<i32>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<i32>)]
    pub iteration_frequency_days: Option<Option<i32>>,
    pub repeat_until_stopped: Option<bool>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<i32>)]
    pub responses_limit: Option<Option<i32>>,
    pub enable_partial_responses: Option<bool>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    pub start_date: Option<Option<DateTime<Utc>>>,
    /// Null continues a survey that was stopped.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    pub end_date: Option<Option<DateTime<Utc>>>,
    pub archived: Option<bool>,
    /// So many responses in each interval, spread evenly over its days. Null or 0 for no
    /// limit.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<i32>)]
    pub response_sampling_limit: Option<Option<i32>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<i32>)]
    pub response_sampling_interval: Option<Option<i32>>,
    /// `day`, `week` or `month`.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    pub response_sampling_interval_type: Option<Option<String>>,
    /// The first interval begins then. Now, if it is left out.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    pub response_sampling_start_date: Option<Option<DateTime<Utc>>>,
    /// Whether other sites may show the page of an `external_survey` inside theirs.
    pub enable_iframe_embedding: Option<bool>,
}

impl SurveyChange {
    /// Whether it writes a flag by more than turning it on and off.
    pub fn changes_flags(&self) -> bool {
        self.targeting_flag_filters.is_some() || self.remove_targeting_flag == Some(true)
    }
}

pub async fn create(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    change: SurveyChange,
) -> Result<Survey, ApiError> {
    if change.name.is_none() {
        return Err(ApiError::Invalid {
            code: "required",
            detail: "This field is required.".into(),
            attr: Some("name".into()),
        });
    }
    let now = Utc::now();
    let blank = Survey {
        id: Uuid::now_v7(),
        team_id: team.id.0,
        name: String::new(),
        description: String::new(),
        r#type: "popover".into(),
        questions: Some(json!([])),
        conditions: None,
        appearance: None,
        translations: None,
        base_language: "en".into(),
        form_content: None,
        linked_flag_id: None,
        linked_flag: None,
        targeting_flag_id: None,
        targeting_flag: None,
        internal_targeting_flag_id: None,
        internal_targeting_flag: None,
        linked_insight_id: None,
        schedule: Some("once".into()),
        iteration_count: None,
        iteration_frequency_days: None,
        repeat_until_stopped: false,
        current_iteration: None,
        current_iteration_start_date: None,
        enable_partial_responses: Some(false),
        responses_limit: None,
        response_sampling_start_date: None,
        response_sampling_interval_type: None,
        response_sampling_interval: None,
        response_sampling_limit: None,
        paused_until: None,
        enable_iframe_embedding: false,
        start_date: None,
        end_date: None,
        resumed_at: None,
        archived: false,
        created_by: user.map(|user| user.0),
        created_by_user: None,
        created_at: now,
        updated_at: now,
        actions: None,
    };
    lock(connection, team).await?;
    save(connection, context, team, user, None, blank, change).await
}

/// The caller commits, and then calls [`committed`].
pub async fn update(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    id: Uuid,
    change: SurveyChange,
) -> Result<Survey, ApiError> {
    lock(connection, team).await?;
    let current = find(connection, team.id, id).await?;
    save(
        connection,
        context,
        team,
        user,
        Some(&current),
        current.clone(),
        change,
    )
    .await
}

/// It can be restored. A running one stops, so that it is not live again by that.
pub async fn delete(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    id: Uuid,
) -> Result<(), ApiError> {
    lock(connection, team).await?;
    let survey = find(connection, team.id, id).await?;
    for flag in [survey.targeting_flag_id, survey.internal_targeting_flag_id] {
        delete_flag(connection, context, team, user, flag).await?;
    }
    record::log(connection, team, user, &survey, "deleted", &[]).await?;
    let delete = "UPDATE surveys SET deleted_at = now(), \
                    end_date = CASE WHEN start_date IS NOT NULL THEN coalesce(end_date, now()) END \
                  WHERE team_id = $1 AND id = $2";
    sqlx::query(delete)
        .bind(team.id)
        .bind(id)
        .execute(connection)
        .await?;
    Ok(())
}

/// Brings back a deleted survey with its flags, under another name if that is taken now.
/// It is a draft or stopped. The caller commits, and then calls [`committed`].
pub async fn restore(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    id: Uuid,
) -> Result<Survey, ApiError> {
    lock(connection, team).await?;
    let find_deleted = "SELECT name, targeting_flag_id, internal_targeting_flag_id FROM surveys \
                        WHERE team_id = $1 AND id = $2 AND deleted_at IS NOT NULL";
    let deleted: Option<(String, Option<i64>, Option<i64>)> = sqlx::query_as(find_deleted)
        .bind(team.id)
        .bind(id)
        .fetch_optional(&mut *connection)
        .await?;
    let Some((name, targeting, internal)) = deleted else {
        // Nothing to do, or there is none at all.
        return find(connection, team.id, id).await;
    };
    for flag in [targeting, internal].into_iter().flatten() {
        let change = FlagChange {
            deleted: Some(false),
            active: Some(false),
            ..FlagChange::default()
        };
        edit::update(connection, context, team, user, flag, change).await?;
    }
    let name = crate::api::free_name(connection, team.id, &name).await?;
    let restore = "UPDATE surveys SET deleted_at = NULL, name = $3, updated_at = now() \
                   WHERE team_id = $1 AND id = $2";
    sqlx::query(restore)
        .bind(team.id)
        .bind(id)
        .bind(name)
        .execute(&mut *connection)
        .await?;
    let survey = find(connection, team.id, id).await?;
    record::log(connection, team, user, &survey, "restored", &[]).await?;
    Ok(survey)
}

/// Makes a change visible to SDKs.
pub async fn committed(team: &Team) {
    app_flags::store::store().changed(team.id);
    app_flags::surveys::changed(team.id).await;
}

/// One change of a team's surveys at a time.
async fn lock(connection: &mut PgConnection, team: &Team) -> Result<(), ApiError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('surveys', $1))")
        .bind(team.id)
        .execute(connection)
        .await?;
    Ok(())
}

async fn save(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    before: Option<&Survey>,
    mut next: Survey,
    mut change: SurveyChange,
) -> Result<Survey, ApiError> {
    let targeting = change.targeting_flag_filters.take();
    let remove = change.remove_targeting_flag == Some(true);
    if change
        .targeting_flag_id
        .is_some_and(|id| Some(id) != next.targeting_flag_id)
    {
        let detail = "A survey has a flag of its own. Send targeting_flag_filters instead.";
        return Err(ApiError::invalid("targeting_flag_id", detail));
    }
    apply(&mut next, change, before.is_none())?;
    let targeted = match &targeting {
        Some(filters) => !filters.is_empty(),
        None => next.targeting_flag_id.is_some() && !remove,
    };
    check_page(&next, targeted)?;
    check_references(connection, team, &mut next, before).await?;
    next.update_iteration(Utc::now());

    if let Some(filters) = targeting.filter(|filters| !filters.is_empty()) {
        next.targeting_flag_id =
            Some(target(connection, context, team, user, &next, filters).await?);
    } else if remove {
        delete_flag(connection, context, team, user, next.targeting_flag_id).await?;
        next.targeting_flag_id = None;
    }
    update_flags(connection, context, team, user, before, &mut next).await?;
    write(connection, &next).await?;
    let saved = find(connection, team.id, next.id).await?;
    let (action, changed) = describe(before, &saved);
    record::log(connection, team, user, &saved, action, &changed).await?;
    Ok(saved)
}

/// Days are added to these dates, which fails near the end of what a date can be.
fn check_dates(change: &SurveyChange) -> Result<(), ApiError> {
    for (attr, date) in [
        ("start_date", change.start_date),
        ("end_date", change.end_date),
        (
            "response_sampling_start_date",
            change.response_sampling_start_date,
        ),
    ] {
        if date
            .flatten()
            .is_some_and(|date| !(1970..=2200).contains(&date.year()))
        {
            return Err(ApiError::invalid(attr, "Use a year from 1970 to 2200."));
        }
    }
    Ok(())
}

fn apply(next: &mut Survey, change: SurveyChange, is_new: bool) -> Result<(), ApiError> {
    check_dates(&change)?;
    pace(next, &change)?;
    if let Some(name) = change.name {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 400 {
            return Err(ApiError::invalid(
                "name",
                "The name needs 1 to 400 characters.",
            ));
        }
        next.name = name.to_owned();
    }
    next.description = change
        .description
        .unwrap_or_else(|| next.description.clone());
    if let Some(kind) = change.r#type.filter(|kind| *kind != next.r#type) {
        if !["popover", "widget", "api", "external_survey"].contains(&kind.as_str()) {
            let detail = "Must be popover, widget, api or external_survey.";
            return Err(ApiError::invalid("type", detail));
        }
        next.r#type = kind;
    }
    if let Some(code) = change.base_language {
        next.base_language = check::base_language(&code)?;
        let base = &next.base_language;
        let used = |all: &Value| {
            let codes = all.as_object().into_iter().flat_map(Map::keys);
            codes
                .into_iter()
                .any(|code| app_flags::surveys::language(code) == *base)
        };
        let survey = next
            .translations
            .as_ref()
            .filter(|_| change.translations.is_none());
        let mut questions = next
            .questions()
            .iter()
            .filter(|_| change.questions.is_none());
        if survey.is_some_and(used) || questions.any(|question| used(&question["translations"])) {
            let detail = "The survey has a translation for this language. Remove it first.";
            return Err(ApiError::invalid("base_language", detail));
        }
    }
    if let Some(questions) = change.questions {
        let new = questions.unwrap_or_else(|| json!([]));
        next.questions = Some(check::questions(
            new,
            &next.base_language,
            next.questions(),
        )?);
    }
    if let Some(translations) = change.translations {
        let check =
            |new| check::survey_translations(new, &next.base_language, next.translations.as_ref());
        next.translations = translations.map(check).transpose()?;
    }
    if let Some(conditions) = change.conditions {
        next.conditions = conditions.map(check::conditions).transpose()?;
    }
    if let Some(appearance) = change.appearance {
        next.appearance = appearance.map(check::appearance).transpose()?;
    }
    if is_new {
        let mut appearance = json!({
            "displayThankYouMessage": true,
            "thankYouMessageHeader": "Thank you for your feedback!",
        });
        if let (Some(all), Some(Value::Object(given))) =
            (appearance.as_object_mut(), next.appearance.take())
        {
            all.extend(given);
        }
        next.appearance = Some(appearance);
    }
    if let Some(content) = change.form_content {
        if content.as_ref().is_some_and(|content| !content.is_object()) {
            return Err(ApiError::invalid("form_content", "An object is needed."));
        }
        next.form_content = content;
    }
    next.linked_flag_id = change.linked_flag_id.unwrap_or(next.linked_flag_id);
    next.linked_insight_id = change.linked_insight_id.unwrap_or(next.linked_insight_id);
    next.enable_partial_responses = change
        .enable_partial_responses
        .or(next.enable_partial_responses);
    if let Some(limit) = change.responses_limit {
        if limit.is_some_and(|limit| limit < 0) {
            return Err(ApiError::invalid("responses_limit", "Must be above 0."));
        }
        next.responses_limit = limit.filter(|limit| *limit > 0);
    }

    // Repeats alone make a survey recurring, as in PostHog.
    let repeats = change
        .iteration_count
        .flatten()
        .is_some_and(|count| count > 0)
        || change.repeat_until_stopped == Some(true);
    let touches_repeats = change.schedule.is_some()
        || change.iteration_count.is_some()
        || change.iteration_frequency_days.is_some()
        || change.repeat_until_stopped.is_some();
    match change.schedule {
        Some(Some(schedule)) if !["once", "recurring", "always"].contains(&schedule.as_str()) => {
            return Err(ApiError::invalid(
                "schedule",
                "Must be once, recurring or always.",
            ));
        }
        Some(None) | None if repeats => next.schedule = Some("recurring".into()),
        Some(schedule) => next.schedule = schedule,
        None => {}
    }
    next.iteration_count = change.iteration_count.unwrap_or(next.iteration_count);
    next.iteration_frequency_days = change
        .iteration_frequency_days
        .unwrap_or(next.iteration_frequency_days);
    next.repeat_until_stopped = change
        .repeat_until_stopped
        .unwrap_or(next.repeat_until_stopped);
    if next.schedule.as_deref() == Some("recurring") {
        if !(1..=MAX_DAYS).contains(&next.iteration_frequency_days.unwrap_or(0)) {
            let detail = format!("Must be between 1 and {MAX_DAYS} days.");
            return Err(ApiError::invalid("iteration_frequency_days", detail));
        }
        if next.repeat_until_stopped {
            next.iteration_count = None;
        } else if !(1..=MAX_ITERATIONS).contains(&next.iteration_count.unwrap_or(0)) {
            let detail =
                format!("Must be between 1 and {MAX_ITERATIONS}, or repeat until stopped.");
            return Err(ApiError::invalid("iteration_count", detail));
        }
    } else if is_new || touches_repeats {
        (next.iteration_count, next.iteration_frequency_days) = (None, None);
        next.repeat_until_stopped = false;
    }

    if let Some(start) = change.start_date {
        next.start_date = start;
    }
    if let Some(end) = change.end_date {
        if next.end_date.is_some() && end.is_none() {
            next.resumed_at = Some(Utc::now());
        }
        next.end_date = end;
    }
    if let (Some(start), Some(end)) = (next.start_date, next.end_date)
        && end < start
    {
        return Err(ApiError::invalid("end_date", "It ends before it starts."));
    }
    next.archived = change.archived.unwrap_or(next.archived);
    next.enable_iframe_embedding = change
        .enable_iframe_embedding
        .unwrap_or(next.enable_iframe_embedding);
    if next.is_running() && next.questions().is_empty() {
        let detail = "Add a question before you launch the survey.";
        return Err(ApiError::invalid("questions", detail));
    }
    let shuffles = next
        .appearance
        .as_ref()
        .is_some_and(|look| look["shuffleQuestions"] == true);
    if shuffles
        && next
            .questions()
            .iter()
            .any(|question| !question["branching"].is_null())
    {
        let detail = "Questions cannot be shuffled if one of them branches.";
        return Err(ApiError::invalid("appearance", detail));
    }
    Ok(())
}

/// How responses are spread over time.
fn pace(next: &mut Survey, change: &SurveyChange) -> Result<(), ApiError> {
    let kind = &change.response_sampling_interval_type;
    if change.response_sampling_limit.is_none()
        && change.response_sampling_interval.is_none()
        && change.response_sampling_start_date.is_none()
        && kind.is_none()
    {
        return Ok(());
    }
    // The number of today is another one now.
    next.paused_until = None;
    let limit = change
        .response_sampling_limit
        .unwrap_or(next.response_sampling_limit);
    let Some(limit) = limit.filter(|limit| *limit != 0) else {
        next.response_sampling_limit = None;
        next.response_sampling_interval = None;
        next.response_sampling_interval_type = None;
        next.response_sampling_start_date = None;
        return Ok(());
    };
    let refuse = |field: &str, detail: &str| {
        let attr = format!("response_sampling_{field}");
        Err(ApiError::invalid(&attr, detail))
    };
    if limit < 0 {
        return refuse("limit", "Must be above 0.");
    }
    let kind = match kind {
        Some(kind) => kind.clone(),
        None => next.response_sampling_interval_type.clone(),
    };
    let kind = kind.unwrap_or_else(|| "week".into());
    if !["day", "week", "month"].contains(&kind.as_str()) {
        return refuse("interval_type", "Must be day, week or month.");
    }
    let count = change
        .response_sampling_interval
        .unwrap_or(next.response_sampling_interval)
        .unwrap_or(1);
    if count < 1 || crate::pace::days(&kind, count) > i64::from(MAX_DAYS) {
        return refuse("interval", "Must be between 1 day and 1 year.");
    }
    let start = change
        .response_sampling_start_date
        .unwrap_or(next.response_sampling_start_date);
    next.response_sampling_limit = Some(limit);
    next.response_sampling_interval = Some(count);
    next.response_sampling_interval_type = Some(kind);
    next.response_sampling_start_date = Some(start.unwrap_or_else(Utc::now));
    Ok(())
}

/// The page of a survey knows nobody: no flags, no address and no events.
fn check_page(next: &Survey, has_targeting: bool) -> Result<(), ApiError> {
    if next.r#type != "external_survey" {
        return Ok(());
    }
    let is_given = |value: &Value| match value {
        Value::Null => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(group) => group
            .get("values")
            .and_then(Value::as_array)
            .is_some_and(|all| !all.is_empty()),
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::Bool(_) => true,
    };
    let conditions = next.conditions.as_ref().and_then(Value::as_object);
    let mut conditions = conditions.into_iter().flatten();
    let attr = match () {
        () if next.linked_flag_id.is_some() => "linked_flag_id",
        () if has_targeting => "targeting_flag_filters",
        // How to compare something is no condition of its own.
        () if conditions.any(|(name, value)| !name.ends_with("MatchType") && is_given(value)) => {
            "conditions"
        }
        () => return Ok(()),
    };
    let detail = "This does not work for a survey on a page of its own. Remove it.";
    Err(ApiError::invalid(attr, detail))
}

/// What it names belongs to the same project.
async fn check_references(
    connection: &mut PgConnection,
    team: &Team,
    next: &mut Survey,
    before: Option<&Survey>,
) -> Result<(), ApiError> {
    let taken = "SELECT EXISTS (SELECT FROM surveys WHERE team_id = $1 AND name = $2 \
                 AND id <> $3 AND deleted_at IS NULL)";
    let taken: bool = sqlx::query_scalar(taken)
        .bind(team.id)
        .bind(&next.name)
        .bind(next.id)
        .fetch_one(&mut *connection)
        .await?;
    if taken {
        return Err(ApiError::Invalid {
            code: "unique",
            detail: "There is already a survey with this name.".into(),
            attr: Some("name".into()),
        });
    }

    let same_flag = before.is_some_and(|before| before.linked_flag_id == next.linked_flag_id);
    let variant = next
        .conditions
        .as_ref()
        .and_then(|conditions| conditions["linkedFlagVariant"].as_str());
    let variant = variant
        .filter(|variant| !variant.is_empty())
        .map(str::to_owned);
    if let Some(flag) = next.linked_flag_id {
        let row = sqlx::query(
            "SELECT key, filters FROM feature_flags \
             WHERE team_id = $1 AND id = $2 AND (deleted_at IS NULL OR $3)",
        );
        let row = row.bind(team.id).bind(flag).bind(same_flag);
        let row = row.fetch_optional(&mut *connection).await?;
        let Some(row) = row else {
            return Err(ApiError::invalid(
                "linked_flag_id",
                "There is no such feature flag.",
            ));
        };
        let filters: Value = row.try_get("filters")?;
        let variants = filters
            .pointer("/multivariate/variants")
            .and_then(Value::as_array);
        let known = |name: &str| {
            variants
                .into_iter()
                .flatten()
                .any(|variant| variant["key"] == name)
        };
        if !same_flag && let Some(name) = variant.filter(|name| name != "any" && !known(name)) {
            let detail = format!("The flag has no variant \"{name}\".");
            return Err(ApiError::invalid("conditions", detail));
        }
    } else if variant.is_some() {
        if before.is_none() {
            let detail = "linkedFlagVariant needs a linked_flag_id.";
            return Err(ApiError::invalid("conditions", detail));
        }
        if let Some(Value::Object(conditions)) = &mut next.conditions {
            conditions.remove("linkedFlagVariant");
        }
    }

    let known_insight =
        before.is_some_and(|before| before.linked_insight_id == next.linked_insight_id);
    if let Some(insight) = next.linked_insight_id.filter(|_| !known_insight) {
        let exists = "SELECT EXISTS (SELECT FROM insights WHERE team_id = $1 AND id = $2 \
                      AND deleted_at IS NULL)";
        let exists: bool = sqlx::query_scalar(exists)
            .bind(team.id)
            .bind(insight)
            .fetch_one(&mut *connection)
            .await?;
        if !exists {
            return Err(ApiError::invalid(
                "linked_insight_id",
                "There is no such insight.",
            ));
        }
    }

    // Actions that were deleted later may stay.
    let known = check::action_ids(before.and_then(|before| before.conditions.as_ref()));
    let mut added = check::action_ids(next.conditions.as_ref());
    added.retain(|id| !known.contains(id));
    added.sort_unstable();
    added.dedup();
    if !added.is_empty() {
        let count = "SELECT count(*) FROM actions WHERE project_id = $1 AND id = ANY($2) \
                     AND deleted_at IS NULL";
        let count: i64 = sqlx::query_scalar(count)
            .bind(team.project_id)
            .bind(&added)
            .fetch_one(connection)
            .await?;
        if count != added.len() as i64 {
            return Err(ApiError::invalid("conditions", "There is no such action."));
        }
    }
    Ok(())
}

async fn create_flag(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    survey: &Survey,
    filters: Map<String, Value>,
    suffix: &str,
) -> Result<i64, ApiError> {
    let random = Uuid::new_v4().simple().to_string();
    let change = FlagChange {
        key: Some(format!("{FLAG_PREFIX}{}{suffix}", &random[..10])),
        name: Some(format!("Targeting flag for survey {}", survey.name)),
        filters: Some(filters),
        active: Some(survey.is_running()),
        ..FlagChange::default()
    };
    Ok(edit::create(connection, context, team, user, change)
        .await?
        .id)
}

async fn delete_flag(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    flag: Option<i64>,
) -> Result<(), ApiError> {
    if let Some(id) = flag
        && state(connection, id).await?.is_some()
    {
        let change = FlagChange {
            deleted: Some(true),
            ..FlagChange::default()
        };
        edit::update(connection, context, team, user, id, change).await?;
    }
    Ok(())
}

/// Whether a flag is on. None if it is gone.
async fn state(connection: &mut PgConnection, flag: i64) -> Result<Option<bool>, ApiError> {
    let state = "SELECT active FROM feature_flags WHERE id = $1 AND deleted_at IS NULL";
    Ok(sqlx::query_scalar(state)
        .bind(flag)
        .fetch_optional(connection)
        .await?)
}

/// Writes the flag that says who sees the survey.
async fn target(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    survey: &Survey,
    filters: Map<String, Value>,
) -> Result<i64, ApiError> {
    let attr = "targeting_flag_filters";
    let groups = filters.get("groups").and_then(Value::as_array);
    let everybody = |group: &Value| {
        let rollout = &group["rollout_percentage"];
        let all = rollout.is_null() || rollout.as_f64() == Some(100.0);
        all && group["properties"].as_array().is_none_or(Vec::is_empty)
    };
    if groups.is_none_or(|groups| groups.is_empty() || groups.iter().any(everybody)) {
        let detail = "These filters show it to everybody. Remove them instead.";
        return Err(ApiError::invalid(attr, detail));
    }
    let existing = match survey.targeting_flag_id {
        Some(id) => state(connection, id).await?.map(|_| id),
        None => None,
    };
    let result = match existing {
        Some(id) => {
            let change = FlagChange {
                filters: Some(filters),
                ..FlagChange::default()
            };
            edit::update(connection, context, team, user, id, change)
                .await
                .map(|flag| flag.id)
        }
        None => create_flag(connection, context, team, user, survey, filters, "").await,
    };
    result.map_err(|error| match error {
        ApiError::Invalid { code, detail, .. } => ApiError::Invalid {
            code,
            detail,
            attr: Some(attr.into()),
        },
        other => other,
    })
}

fn wait_days(survey: &Survey) -> Option<i64> {
    let days = &survey.conditions.as_ref()?["seenSurveyWaitPeriodInDays"];
    days.as_f64()
        .map(|days| days as i64)
        .filter(|days| *days > 0)
}

/// What posthog-js adds to the properties that it sets on a person.
fn interaction_key(survey: &Survey) -> String {
    match survey.current_iteration {
        Some(iteration) => format!("{}/{iteration}", survey.id),
        None => survey.id.to_string(),
    }
}

/// Nobody who has answered or dismissed it, or saw any survey in the wait period.
fn internal_filters(survey: &Survey) -> Map<String, Value> {
    let key = interaction_key(survey);
    let not_set = |key: String| json!({"key": key, "value": "is_not_set", "operator": "is_not_set", "type": "person"});
    let group = |last: Option<Value>| {
        let mut properties = vec![
            not_set(format!("$survey_dismissed/{key}")),
            not_set(format!("$survey_responded/{key}")),
        ];
        properties.extend(last);
        json!({"variant": "", "rollout_percentage": 100, "properties": properties})
    };
    let seen = "$survey_last_seen_date";
    let groups = match wait_days(survey) {
        None => vec![group(None)],
        Some(days) => vec![
            group(Some(not_set(seen.into()))),
            group(Some(json!({
                "key": seen, "value": format!("{days}d"), "operator": "is_date_before",
                "type": "person",
            }))),
        ],
    };
    Map::from_iter([("groups".to_owned(), groups.into())])
}

/// Keeps the flags on exactly while the survey runs.
async fn update_flags(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    before: Option<&Survey>,
    next: &mut Survey,
) -> Result<(), ApiError> {
    let running = next.is_running();
    let internal = match next.internal_targeting_flag_id {
        Some(id) => state(connection, id).await?.map(|active| (id, active)),
        None => None,
    };
    if let Some((id, active)) = internal {
        let same = |before: &Survey| {
            interaction_key(before) == interaction_key(next) && wait_days(before) == wait_days(next)
        };
        let filters = (!before.is_some_and(same)).then(|| internal_filters(next));
        if filters.is_some() || active != running {
            let change = FlagChange {
                filters,
                active: Some(running),
                ..FlagChange::default()
            };
            switch(connection, context, team, user, id, change).await?;
        }
    } else {
        let filters = internal_filters(next);
        let id = create_flag(connection, context, team, user, next, filters, "-custom").await?;
        next.internal_targeting_flag_id = Some(id);
    }
    if let Some(id) = next.targeting_flag_id
        && state(connection, id)
            .await?
            .is_some_and(|active| active != running)
    {
        let change = FlagChange {
            active: Some(running),
            ..FlagChange::default()
        };
        switch(connection, context, team, user, id, change).await?;
    }
    Ok(())
}

/// A survey can always be stopped, even if something depends on its flag.
async fn switch(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    flag: i64,
    change: FlagChange,
) -> Result<(), ApiError> {
    let stops = change.active == Some(false);
    match edit::update(connection, context, team, user, flag, change).await {
        Err(ApiError::Invalid { detail, .. }) if stops => {
            tracing::warn!(flag, detail, "the flag of a stopped survey stays on");
            Ok(())
        }
        result => result.map(drop),
    }
}

async fn write(connection: &mut PgConnection, survey: &Survey) -> Result<(), ApiError> {
    const WRITE: &str = "\
        INSERT INTO surveys (id, team_id, name, description, type, questions, conditions, \
          appearance, translations, base_language, form_content, linked_flag_id, \
          targeting_flag_id, internal_targeting_flag_id, linked_insight_id, schedule, \
          iteration_count, iteration_frequency_days, repeat_until_stopped, current_iteration, \
          current_iteration_start_date, enable_partial_responses, responses_limit, start_date, \
          end_date, resumed_at, archived, created_by, enable_iframe_embedding, \
          response_sampling_start_date, response_sampling_interval_type, \
          response_sampling_interval, response_sampling_limit, paused_until) \
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, \
          $19, $20, $21, $22, $23, $24, $25, $26, $27, $28, \
          $29, $30, $31, $32, $33, $34) \
        ON CONFLICT (id) DO UPDATE SET name = excluded.name, description = excluded.description, \
          type = excluded.type, questions = excluded.questions, conditions = excluded.conditions, \
          appearance = excluded.appearance, translations = excluded.translations, \
          base_language = excluded.base_language, form_content = excluded.form_content, \
          linked_flag_id = excluded.linked_flag_id, targeting_flag_id = excluded.targeting_flag_id, \
          internal_targeting_flag_id = excluded.internal_targeting_flag_id, \
          linked_insight_id = excluded.linked_insight_id, schedule = excluded.schedule, \
          iteration_count = excluded.iteration_count, \
          iteration_frequency_days = excluded.iteration_frequency_days, \
          repeat_until_stopped = excluded.repeat_until_stopped, \
          current_iteration = excluded.current_iteration, \
          current_iteration_start_date = excluded.current_iteration_start_date, \
          enable_partial_responses = excluded.enable_partial_responses, \
          responses_limit = excluded.responses_limit, start_date = excluded.start_date, \
          end_date = excluded.end_date, resumed_at = excluded.resumed_at, \
          archived = excluded.archived, \
          enable_iframe_embedding = excluded.enable_iframe_embedding, \
          response_sampling_start_date = excluded.response_sampling_start_date, \
          response_sampling_interval_type = excluded.response_sampling_interval_type, \
          response_sampling_interval = excluded.response_sampling_interval, \
          response_sampling_limit = excluded.response_sampling_limit, \
          paused_until = excluded.paused_until, updated_at = now()";
    sqlx::query(WRITE)
        .bind(survey.id)
        .bind(survey.team_id)
        .bind(&survey.name)
        .bind(&survey.description)
        .bind(&survey.r#type)
        .bind(&survey.questions)
        .bind(&survey.conditions)
        .bind(&survey.appearance)
        .bind(&survey.translations)
        .bind(&survey.base_language)
        .bind(&survey.form_content)
        .bind(survey.linked_flag_id)
        .bind(survey.targeting_flag_id)
        .bind(survey.internal_targeting_flag_id)
        .bind(survey.linked_insight_id)
        .bind(&survey.schedule)
        .bind(survey.iteration_count)
        .bind(survey.iteration_frequency_days)
        .bind(survey.repeat_until_stopped)
        .bind(survey.current_iteration)
        .bind(survey.current_iteration_start_date)
        .bind(survey.enable_partial_responses)
        .bind(survey.responses_limit)
        .bind(survey.start_date)
        .bind(survey.end_date)
        .bind(survey.resumed_at)
        .bind(survey.archived)
        .bind(survey.created_by)
        .bind(survey.enable_iframe_embedding)
        .bind(survey.response_sampling_start_date)
        .bind(&survey.response_sampling_interval_type)
        .bind(survey.response_sampling_interval)
        .bind(survey.response_sampling_limit)
        .bind(survey.paused_until)
        .execute(connection)
        .await?;
    Ok(())
}

/// What happened, for the activity log.
fn describe(before: Option<&Survey>, after: &Survey) -> (&'static str, Vec<&'static str>) {
    let Some(before) = before else {
        return ("created", vec![]);
    };
    let mut changed = Vec::new();
    macro_rules! compare {
        ($($field:ident)*) => {
            $(if before.$field != after.$field {
                changed.push(stringify!($field).trim_start_matches("r#"));
            })*
        };
    }
    compare!(name description r#type questions conditions appearance translations base_language
             form_content linked_flag_id targeting_flag linked_insight_id schedule iteration_count
             iteration_frequency_days repeat_until_stopped current_iteration
             enable_partial_responses responses_limit start_date end_date archived
             enable_iframe_embedding response_sampling_limit response_sampling_interval
             response_sampling_interval_type);
    let action = match () {
        () if before.start_date.is_none() && after.start_date.is_some() => "launched",
        () if before.end_date.is_none() && after.end_date.is_some() => "stopped",
        () if before.end_date.is_some() && after.end_date.is_none() => "resumed",
        () => "updated",
    };
    (action, changed)
}
