//! Running surveys as SDKs read them: the answer of `/api/surveys`, and the entry in the
//! remote config.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::teams::Team;
use chrono::{DateTime, Utc};
use moka::future::Cache;
use serde_json::{Map, Value, json};
use tokio::sync::Semaphore;
use uuid::Uuid;

/// The keys of flags that belong to a survey. SDKs look for this.
pub const FLAG_PREFIX: &str = "survey-targeting-";

/// Texts of the whole survey that can be translated.
pub const TEXTS: [&str; 9] = [
    "thankYouMessageHeader",
    "thankYouMessageDescription",
    "thankYouMessageCloseButtonText",
    "introScreenHeader",
    "introScreenDescription",
    "introScreenButtonText",
    "submitButtonText",
    "backButtonText",
    "skipButtonText",
];

/// The remote config is loaded with every page.
static RUNNING: LazyLock<Cache<i64, Arc<Vec<Value>>>> = LazyLock::new(|| {
    Cache::builder()
        .max_capacity(1000)
        .time_to_live(Duration::from_secs(10))
        .build()
});

/// Call this after a change of a survey.
pub async fn changed(team: TeamId) {
    RUNNING.invalidate(&team.0).await;
    PAGES.invalidate_all();
    OPEN_PAGES.invalidate_all();
}

pub async fn running(context: &Context, team: &Team) -> Result<Arc<Vec<Value>>, ApiError> {
    let found = RUNNING.try_get_with(team.id.0, read(context, team)).await;
    found.map_err(|error| {
        tracing::warn!(%error, team = %team.id, "surveys cannot be read");
        ApiError::Unavailable("The database is busy.".into())
    })
}

/// `false` turns surveys off in the SDK.
pub async fn remote_config(context: &Context, team: &Team) -> Value {
    if team.settings["surveys_opt_in"] != true {
        return json!(false);
    }
    let surveys = tokio::time::timeout(Duration::from_secs(2), running(context, team)).await;
    match surveys {
        Ok(Ok(surveys)) if !surveys.is_empty() => json!(*surveys),
        _ => json!(false),
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    team_id: i64,
    name: String,
    #[sqlx(rename = "type")]
    kind: String,
    questions: Option<Value>,
    conditions: Option<Value>,
    actions: Option<Value>,
    appearance: Option<Value>,
    translations: Option<Value>,
    base_language: String,
    linked_flag_key: Option<String>,
    targeting_flag_key: Option<String>,
    internal_targeting_flag_key: Option<String>,
    start_date: Option<DateTime<Utc>>,
    current_iteration: Option<i32>,
    current_iteration_start_date: Option<DateTime<Utc>>,
    schedule: Option<String>,
    enable_partial_responses: Option<bool>,
    enable_iframe_embedding: bool,
    is_open: bool,
}

/// The actions that the conditions of the survey `s` name.
#[macro_export]
macro_rules! survey_actions {
    () => {
        "(SELECT jsonb_agg(jsonb_build_object('id', a.id, 'name', a.name, 'steps', a.steps)) \
          FROM actions a JOIN teams t ON t.project_id = a.project_id \
          WHERE t.id = s.team_id AND a.deleted_at IS NULL AND a.id::text IN \
            (SELECT id #>> '{}' FROM jsonb_path_query(s.conditions, '$.actions.values[*].id') id))"
    };
}

/// Whether the survey `s` takes answers now.
macro_rules! is_open {
    () => {
        "(NOT s.archived AND s.start_date IS NOT NULL AND s.end_date IS NULL \
          AND (s.paused_until IS NULL OR s.paused_until <= now()))"
    };
}

macro_rules! find {
    ($rest:literal) => {
        concat!(
            "SELECT s.*, ",
            is_open!(),
            " AS is_open, linked.key AS linked_flag_key, targeting.key AS targeting_flag_key, ",
            "internal.key AS internal_targeting_flag_key, ",
            survey_actions!(),
            " AS actions FROM surveys s ",
            "LEFT JOIN feature_flags linked ON linked.id = s.linked_flag_id ",
            "LEFT JOIN feature_flags targeting ON targeting.id = s.targeting_flag_id ",
            "LEFT JOIN feature_flags internal ON internal.id = s.internal_targeting_flag_id ",
            $rest
        )
    };
}

async fn read(context: &Context, team: &Team) -> Result<Arc<Vec<Value>>, sqlx::Error> {
    // Two that want to show at the same time: the one launched first wins.
    const FIND: &str = concat!(
        find!("WHERE s.team_id = $1 AND s.type <> 'external_survey' AND "),
        is_open!(),
        " ORDER BY s.start_date, s.created_at, s.id"
    );
    let rows: Vec<Row> = sqlx::query_as(FIND)
        .bind(team.id)
        .fetch_all(&context.postgres)
        .await?;
    Ok(Arc::new(rows.into_iter().map(show).collect()))
}

fn show(row: Row) -> Value {
    let mut survey = json!({
        "id": row.id,
        "name": row.name,
        "type": row.kind,
        "linked_flag_key": row.linked_flag_key,
        "targeting_flag_key": row.targeting_flag_key,
        "internal_targeting_flag_key": row.internal_targeting_flag_key,
        "questions": row.questions.map(|questions| public_questions(questions, &row.base_language)),
        "conditions": with_actions(row.conditions, row.actions),
        "appearance": row.appearance.map(appearance),
        "start_date": row.start_date,
        "end_date": null,
        "current_iteration": row.current_iteration,
        "current_iteration_start_date": row.current_iteration_start_date,
        "schedule": row.schedule,
        "enable_partial_responses": row.enable_partial_responses,
    });
    let translations = row
        .translations
        .and_then(|all| translations(all, &row.base_language));
    if let Some(mut translations) = translations {
        for translation in translations.values_mut().filter_map(Value::as_object_mut) {
            // The description is a note of the team.
            translation.retain(|field, _| field == "name" || TEXTS.contains(&field.as_str()));
        }
        survey["translations"] = translations.into();
    }
    survey
}

/// A survey on a page of its own.
#[derive(Debug, Clone)]
pub struct Page {
    /// As SDKs get it, but only [`ON_PAGES`].
    pub survey: Value,
    /// Of the project, for the answers.
    pub token: String,
    pub language: String,
    pub is_open: bool,
    /// Whether other sites may show it inside theirs.
    pub can_embed: bool,
}

/// Also remembers ids that do not exist.
static PAGES: LazyLock<Cache<Uuid, Option<Arc<Page>>>> = LazyLock::new(|| {
    Cache::builder()
        .max_capacity(1000)
        .time_to_live(Duration::from_secs(10))
        .build()
});
/// The last answer for surveys that are open, for when there is no turn to read: whoever
/// asks for many made-up ids does not keep others from a real survey.
static OPEN_PAGES: LazyLock<Cache<Uuid, Arc<Page>>> = LazyLock::new(|| {
    Cache::builder()
        .max_capacity(1000)
        .time_to_live(Duration::from_secs(600))
        .build()
});

/// What the page needs of a survey. The name is its title, and goes with the answers.
/// Everything else, such as the conditions, is nothing for people with only the link.
const ON_PAGES: [&str; 9] = [
    "id",
    "name",
    "type",
    "questions",
    "appearance",
    "translations",
    "enable_partial_responses",
    "current_iteration",
    "current_iteration_start_date",
];

/// Anybody can ask for any id. That must not take the connections of the others.
static READS: Semaphore = Semaphore::const_new(4);

pub async fn page(context: &Context, id: Uuid) -> Result<Option<Arc<Page>>, ApiError> {
    let read = async {
        let permit = tokio::time::timeout(Duration::from_secs(2), READS.acquire()).await;
        let busy = || ApiError::Unavailable("Too many requests at once.".into());
        let _permit = permit.map_err(|_| busy())?.map_err(|_| busy())?;
        const FIND: &str =
            find!("WHERE s.id = $1 AND s.type = 'external_survey' AND s.deleted_at IS NULL");
        let row: Option<Row> = sqlx::query_as(FIND)
            .bind(id)
            .fetch_optional(&context.postgres)
            .await?;
        let Some(row) = row else { return Ok(None) };
        let Some(team) = context.teams.by_id(TeamId(row.team_id)).await? else {
            return Ok(None);
        };
        let (language, is_open) = (row.base_language.clone(), row.is_open);
        let can_embed = row.enable_iframe_embedding;
        let mut survey = show(row);
        if let Some(survey) = survey.as_object_mut() {
            survey.retain(|name, _| ON_PAGES.contains(&name.as_str()));
        }
        Ok(Some(Arc::new(Page {
            token: team.api_token.clone(),
            language,
            is_open,
            can_embed,
            survey,
        })))
    };
    let error: Arc<ApiError> = match PAGES.try_get_with(id, read).await {
        Ok(found) => {
            match &found {
                Some(page) if page.is_open => OPEN_PAGES.insert(id, page.clone()).await,
                _ => OPEN_PAGES.invalidate(&id).await,
            }
            return Ok(found);
        }
        Err(error) => error,
    };
    report(&error);
    match OPEN_PAGES.get(&id).await {
        Some(page) => Ok(Some(page)),
        None => Err(ApiError::Unavailable("The database is busy.".into())),
    }
}

/// At most one line every 10 seconds, or many requests would push others out of the log.
fn report(error: &ApiError) {
    static NEXT: AtomicI64 = AtomicI64::new(0);
    let now = Utc::now().timestamp();
    let next = NEXT.load(Ordering::Relaxed);
    let swap = |next| NEXT.compare_exchange(next, now + 10, Ordering::Relaxed, Ordering::Relaxed);
    if now >= next && swap(next).is_ok() {
        tracing::warn!(%error, "the page of a survey cannot be read");
    }
}

/// `bottom-right` is an old name, which SDKs show as `right`.
pub fn appearance(mut appearance: Value) -> Value {
    if appearance["position"] == "bottom-right" {
        appearance["position"] = "right".into();
    }
    appearance
}

fn public_questions(mut questions: Value, base: &str) -> Value {
    for question in questions.as_array_mut().into_iter().flatten() {
        let Some(question) = question.as_object_mut() else {
            continue;
        };
        question.remove("isNpsQuestion");
        if let Some(all) = question.remove("translations")
            && let Some(translations) = translations(all, base)
        {
            question.insert("translations".into(), translations.into());
        }
    }
    questions
}

/// Puts what the actions match into the conditions. An action that is gone stays, and
/// matches nothing: without any action the survey would show to everybody.
pub fn with_actions(conditions: Option<Value>, actions: Option<Value>) -> Option<Value> {
    let mut conditions = conditions?;
    let found = actions.as_ref().and_then(Value::as_array);
    let named = conditions.pointer_mut("/actions/values");
    for named in named.and_then(Value::as_array_mut).into_iter().flatten() {
        let same = |action: &&Value| action["id"] == named["id"];
        *named = match found.and_then(|found| found.iter().find(same)) {
            Some(action) => action.clone(),
            None => json!({"id": named["id"], "name": null, "steps": []}),
        };
    }
    Some(conditions)
}

/// The form in which SDKs look for a language.
pub fn language(code: &str) -> String {
    code.trim().to_lowercase().replace('_', "-")
}

/// Whether a browser can have this language: `es`, `es-mx`.
pub fn is_language(code: &str) -> bool {
    let mut parts = code.split('-');
    let first = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    let is_part = |part: &&str| {
        let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
        (2..=8).contains(&part.len()) && part.bytes().all(allowed)
    };
    (2..=3).contains(&first.len())
        && first.bytes().all(|byte| byte.is_ascii_lowercase())
        && rest.len() <= 3
        && rest.iter().all(is_part)
}

/// Those that an SDK can find.
fn translations(all: Value, base: &str) -> Option<Map<String, Value>> {
    let Value::Object(all) = all else { return None };
    let base = language(base);
    let usable = all.into_iter().filter_map(|(code, translation)| {
        let code = language(&code);
        let usable = is_language(&code) && code != base && translation.is_object();
        usable.then_some((code, translation))
    });
    let usable: Map<String, Value> = usable.collect();
    (!usable.is_empty()).then_some(usable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages() {
        for code in ["en", "es-mx", "zh-hant-tw"] {
            assert!(is_language(code), "{code}");
        }
        for code in ["", "e", "english", "default", "es-", "es-MX", "es-x"] {
            assert!(!is_language(code), "{code}");
        }
        let all = json!({"ES_mx": {"name": "a"}, "en": {"name": "b"}, "original": {}, "de": 1});
        let usable = translations(all, "en").unwrap();
        assert_eq!(Value::Object(usable), json!({"es-mx": {"name": "a"}}));
        assert_eq!(translations(json!({"en": {}}), "EN"), None);
    }

    #[tokio::test]
    async fn an_open_page_without_a_turn() {
        let context = app_core::testing::context();
        let id = Uuid::now_v7();
        let page = Page {
            survey: json!({}),
            token: "phc_test".into(),
            language: "en".into(),
            is_open: true,
            can_embed: false,
        };
        OPEN_PAGES.insert(id, Arc::new(page)).await;
        let _all = READS.acquire_many(4).await.unwrap();
        assert!(super::page(&context, id).await.unwrap().is_some());
        let unknown = super::page(&context, Uuid::now_v7()).await;
        assert!(matches!(unknown, Err(ApiError::Unavailable(_))));
        changed(TeamId(1)).await;
        assert!(super::page(&context, id).await.is_err(), "after a change");
    }

    #[test]
    fn an_action_that_is_gone_matches_nothing() {
        let conditions = json!({"url": "/a", "actions": {"values": [{"id": 1}, {"id": 2}]}});
        let actions = json!([{"id": 2, "name": "Buy", "steps": [{"event": "buy"}]}]);
        let conditions = with_actions(Some(conditions), Some(actions)).unwrap();
        assert_eq!(
            conditions["actions"]["values"],
            json!([{"id": 1, "name": null, "steps": []},
                   {"id": 2, "name": "Buy", "steps": [{"event": "buy"}]}])
        );
    }
}
