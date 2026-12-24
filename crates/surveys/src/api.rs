//! The API to manage surveys and read their results, in PostHog's format.

use std::collections::HashMap;

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::{TeamId, UserId};
use app_flags::{Input, Page, PageQuery, Params, QueryOf, with_slash};
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use crate::change::{self, SurveyChange, committed};
use crate::record::{self, Survey, SurveyView, select};
use crate::results::{self, AnswerFilter, Selection, Window};

const TAG: &str = "surveys";
/// As in PostHog.
const MAX_TARGETS: usize = 50;
const MAX_EXPORT: usize = 50_000;

pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for endpoints in [
        routes!(list, create),
        routes!(responses_count),
        routes!(all_stats),
        routes!(question_labels),
        routes!(all_activity),
        routes!(get, update, replace, delete),
        routes!(restore),
        routes!(launch),
        routes!(stop),
        routes!(duplicate),
        routes!(stats),
        routes!(responses),
        routes!(export),
        routes!(archive_response),
        routes!(unarchive_response),
        routes!(archived_responses),
        routes!(activity),
    ] {
        router = with_slash(router, endpoints);
    }
    router
}

async fn access(
    context: &Context,
    headers: &HeaderMap,
    team: i64,
    write: bool,
) -> Result<TeamAccess, ApiError> {
    let object = "survey";
    let scope = Scope { object, write };
    context.auth.team(headers, TeamId(team), scope).await
}

async fn read(context: &Context, team: TeamId, id: Uuid) -> Result<Survey, ApiError> {
    let mut connection = context.postgres.acquire().await?;
    record::find(&mut connection, team, id).await
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct ListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    /// In the name or the description.
    search: Option<String>,
    archived: Option<bool>,
    r#type: Option<String>,
    /// `draft`, `running` or `complete`.
    status: Option<String>,
    linked_flag_id: Option<i64>,
    created_by: Option<i64>,
    /// Ids with commas.
    ids: Option<String>,
}

fn ids(text: Option<&str>, attr: &str) -> Result<Option<Vec<Uuid>>, ApiError> {
    let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
        return Ok(None);
    };
    let ids = text
        .split(',')
        .map(|id| id.trim().parse())
        .collect::<Result<_, _>>();
    ids.map(Some)
        .map_err(|_| ApiError::invalid(attr, "A list of ids is needed."))
}

/// Lists the surveys of a project, the newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/surveys", operation_id = "listSurveys",
    tag = TAG, params(("team_id" = i64, Path), ListQuery),
    responses((status = 200, body = Page<SurveyView>)))]
async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ListQuery>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<SurveyView>>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let page = PageQuery::new(query.limit, query.offset)?;
    let status = query.status.as_deref().filter(|status| !status.is_empty());
    if status.is_some_and(|status| !["draft", "running", "complete"].contains(&status)) {
        return Err(ApiError::invalid(
            "status",
            "Must be draft, running or complete.",
        ));
    }
    macro_rules! chosen {
        ($start:literal, $end:literal) => {
            concat!(
                $start,
                "WHERE s.team_id = $1 AND s.deleted_at IS NULL AND ($2::text IS NULL ",
                "OR strpos(lower(s.name || ' ' || s.description), lower($2)) > 0) ",
                "AND ($3::boolean IS NULL OR s.archived = $3) AND ($4::text IS NULL OR s.type = $4) ",
                "AND ($5::text IS NULL OR $5 = CASE WHEN s.end_date IS NOT NULL THEN 'complete' ",
                "WHEN s.start_date IS NULL THEN 'draft' ELSE 'running' END) ",
                "AND ($6::bigint IS NULL OR s.linked_flag_id = $6) ",
                "AND ($7::bigint IS NULL OR s.created_by = $7) ",
                "AND ($8::uuid[] IS NULL OR s.id = ANY($8)) ",
                $end
            )
        };
    }
    let search = query
        .search
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let wanted = ids(query.ids.as_deref(), "ids")?;
    macro_rules! bind {
        ($query:expr) => {
            $query
                .bind(access.team.id)
                .bind(search)
                .bind(query.archived)
                .bind(&query.r#type)
                .bind(status)
                .bind(query.linked_flag_id)
                .bind(query.created_by)
                .bind(&wanted)
        };
    }
    const COUNT: &str = chosen!("SELECT count(*) FROM surveys s ", "");
    let count = bind!(sqlx::query_scalar(COUNT));
    let found = concat!(
        select!(""),
        chosen!(
            "",
            "ORDER BY s.created_at DESC, s.id DESC LIMIT $9 OFFSET $10"
        )
    );
    let rows = bind!(sqlx::query_as(found))
        .bind(page.limit)
        .bind(page.offset);
    let (count, rows): (i64, Vec<Survey>) = tokio::try_join!(
        count.fetch_one(&context.postgres),
        rows.fetch_all(&context.postgres)
    )?;
    let results = rows.into_iter().map(Survey::show).collect();
    Ok(Json(page.answer(&context, &uri, count, results)))
}

/// Creates a survey. It starts when it is launched.
#[utoipa::path(post, path = "/api/projects/{team_id}/surveys", operation_id = "createSurvey",
    tag = TAG, params(("team_id" = i64, Path)), request_body = SurveyChange,
    responses((status = 201, body = SurveyView)))]
async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(change): Input<SurveyChange>,
) -> Result<(StatusCode, Json<SurveyView>), ApiError> {
    let access = access(&context, &headers, team, true).await?;
    check_flag_scope(&context, &headers, team, &change).await?;
    let mut transaction = context.postgres.begin().await?;
    let survey = change::create(
        &mut transaction,
        &context,
        &access.team,
        access.user_id,
        change,
    )
    .await?;
    transaction.commit().await?;
    committed(&access.team).await;
    Ok((StatusCode::CREATED, Json(survey.show())))
}

/// A key for surveys alone must not write the conditions of a flag.
async fn check_flag_scope(
    context: &Context,
    headers: &HeaderMap,
    team: i64,
    change: &SurveyChange,
) -> Result<(), ApiError> {
    if change.changes_flags() {
        let scope = Scope::write("feature_flag");
        context.auth.team(headers, TeamId(team), scope).await?;
    }
    Ok(())
}

/// Returns one survey.
#[utoipa::path(get, path = "/api/projects/{team_id}/surveys/{id}", operation_id = "getSurvey",
    tag = TAG, params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = SurveyView)))]
async fn get(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<SurveyView>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    Ok(Json(read(&context, access.team.id, id).await?.show()))
}

async fn change(
    context: &Context,
    headers: &HeaderMap,
    (team, id): (i64, Uuid),
    decide: impl FnOnce(&Survey) -> Result<Option<SurveyChange>, ApiError>,
) -> Result<Json<SurveyView>, ApiError> {
    let access = access(context, headers, team, true).await?;
    let current = read(context, access.team.id, id).await?;
    let Some(change) = decide(&current)? else {
        return Ok(Json(current.show()));
    };
    let mut transaction = context.postgres.begin().await?;
    let user = access.user_id;
    let survey = change::update(&mut transaction, context, &access.team, user, id, change).await?;
    transaction.commit().await?;
    committed(&access.team).await;
    Ok(Json(survey.show()))
}

/// Changes a survey. `end_date: null` continues one that was stopped.
#[utoipa::path(patch, path = "/api/projects/{team_id}/surveys/{id}",
    operation_id = "updateSurvey", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = SurveyChange,
    responses((status = 200, body = SurveyView)))]
async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
    Input(wanted): Input<SurveyChange>,
) -> Result<Json<SurveyView>, ApiError> {
    access(&context, &headers, team, true).await?;
    check_flag_scope(&context, &headers, team, &wanted).await?;
    change(&context, &headers, (team, id), |_| Ok(Some(wanted))).await
}

/// The same as PATCH.
#[utoipa::path(put, path = "/api/projects/{team_id}/surveys/{id}",
    operation_id = "replaceSurvey", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = SurveyChange,
    responses((status = 200, body = SurveyView)))]
async fn replace(
    state: State<Context>,
    params: Params<(i64, Uuid)>,
    headers: HeaderMap,
    input: Input<SurveyChange>,
) -> Result<Json<SurveyView>, ApiError> {
    update(state, params, headers, input).await
}

/// Deletes a survey and its flags. The events stay, and `restore` brings it back.
#[utoipa::path(delete, path = "/api/projects/{team_id}/surveys/{id}",
    operation_id = "deleteSurvey", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), responses((status = 204)))]
async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let mut transaction = context.postgres.begin().await?;
    change::delete(&mut transaction, &context, &access.team, access.user_id, id).await?;
    transaction.commit().await?;
    committed(&access.team).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Brings back a deleted survey. It is a draft or stopped, and has another name if that is taken.
#[utoipa::path(post, path = "/api/projects/{team_id}/surveys/{id}/restore",
    operation_id = "restoreSurvey", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = SurveyView)))]
async fn restore(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<SurveyView>, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let mut transaction = context.postgres.begin().await?;
    let survey =
        change::restore(&mut transaction, &context, &access.team, access.user_id, id).await?;
    transaction.commit().await?;
    committed(&access.team).await;
    Ok(Json(survey.show()))
}

/// Starts a survey now. Changes nothing if it runs.
#[utoipa::path(post, path = "/api/projects/{team_id}/surveys/{id}/launch",
    operation_id = "launchSurvey", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = SurveyView)))]
async fn launch(
    State(context): State<Context>,
    Params(params): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<SurveyView>, ApiError> {
    change(&context, &headers, params, |survey| {
        let refuse = |detail: &str| Err(ApiError::invalid("start_date", detail));
        match survey {
            Survey { archived: true, .. } => refuse("The survey is archived. Restore it first."),
            Survey {
                end_date: Some(_), ..
            } => refuse("The survey was stopped. Resume it instead."),
            Survey {
                start_date: Some(start),
                ..
            } if *start <= Utc::now() => Ok(None),
            _ => Ok(Some(SurveyChange {
                start_date: Some(Some(Utc::now())),
                ..SurveyChange::default()
            })),
        }
    })
    .await
}

/// Stops a survey now. Changes nothing if it was stopped before.
#[utoipa::path(post, path = "/api/projects/{team_id}/surveys/{id}/stop",
    operation_id = "stopSurvey", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = SurveyView)))]
async fn stop(
    State(context): State<Context>,
    Params(params): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<SurveyView>, ApiError> {
    change(&context, &headers, params, |survey| {
        let refuse = |detail: &str| Err(ApiError::invalid("end_date", detail));
        match survey {
            Survey { archived: true, .. } => refuse("The survey is archived."),
            Survey {
                start_date: None, ..
            } => refuse("The survey was never launched."),
            Survey {
                end_date: Some(_), ..
            } => Ok(None),
            _ => Ok(Some(SurveyChange {
                end_date: Some(Some(Utc::now())),
                ..SurveyChange::default()
            })),
        }
    })
    .await
}

#[derive(Debug, Deserialize, ToSchema)]
struct DuplicateRequest {
    /// Ids of projects. This one is allowed too.
    target_team_ids: Vec<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
struct Duplicate {
    team_id: i64,
    survey_id: Uuid,
    name: String,
}

#[derive(Debug, Serialize, ToSchema)]
struct Duplicates {
    created_surveys: Vec<Duplicate>,
    count: usize,
}

/// Copies a survey as a draft, to all of the projects or to none. Flags, actions and
/// events stay behind, except in the same project.
#[utoipa::path(post, path = "/api/projects/{team_id}/surveys/{id}/duplicate_to_projects",
    operation_id = "duplicateSurvey", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = DuplicateRequest,
    responses((status = 201, body = Duplicates)))]
async fn duplicate(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
    Input(mut request): Input<DuplicateRequest>,
) -> Result<(StatusCode, Json<Duplicates>), ApiError> {
    let source = access(&context, &headers, team, true).await?;
    let survey = read(&context, source.team.id, id).await?;
    let attr = "target_team_ids";
    request.target_team_ids.sort_unstable();
    request.target_team_ids.dedup();
    if !(1..=MAX_TARGETS).contains(&request.target_team_ids.len()) {
        let detail = format!("Between 1 and {MAX_TARGETS} projects are needed.");
        return Err(ApiError::invalid(attr, detail));
    }
    let mut targets = Vec::new();
    for target in request.target_team_ids {
        match access(&context, &headers, target, true).await {
            Ok(access) if access.team.organization_id == source.team.organization_id => {
                targets.push(access);
            }
            Ok(_) | Err(ApiError::NotFound | ApiError::Forbidden | ApiError::Refused(_)) => {
                return Err(ApiError::invalid(
                    attr,
                    "One of the projects was not found.",
                ));
            }
            Err(error) => return Err(error),
        }
    }
    // The copy in the same project gets a copy of the flag.
    let is_home = |target: &TeamAccess| target.team.id == source.team.id;
    if survey.targeting_flag.is_some() && targets.iter().any(is_home) {
        let scope = Scope::write("feature_flag");
        context.auth.team(&headers, source.team.id, scope).await?;
    }
    let mut transaction = context.postgres.begin().await?;
    let mut created_surveys = Vec::new();
    for target in &targets {
        let home = target.team.id == source.team.id;
        let name = free_name(&mut transaction, target.team.id, &survey.name).await?;
        let change = copy(&survey, name, home);
        let user = target.user_id;
        let copy = change::create(&mut transaction, &context, &target.team, user, change).await?;
        created_surveys.push(Duplicate {
            team_id: target.team.id.0,
            survey_id: copy.id,
            name: copy.name,
        });
    }
    transaction.commit().await?;
    for target in &targets {
        committed(&target.team).await;
    }
    let count = created_surveys.len();
    let created = Duplicates {
        created_surveys,
        count,
    };
    Ok((StatusCode::CREATED, Json(created)))
}

/// The same name, or `name (copy)`, `name (copy 2)` and so on.
pub(crate) async fn free_name(
    connection: &mut sqlx::PgConnection,
    team: TeamId,
    name: &str,
) -> Result<String, ApiError> {
    let taken = "SELECT name FROM surveys WHERE team_id = $1 AND deleted_at IS NULL";
    let taken: Vec<String> = sqlx::query_scalar(taken)
        .bind(team)
        .fetch_all(connection)
        .await?;
    let short: String = name.chars().take(380).collect();
    let copies = (1..).map(|number| match number {
        1 => format!("{short} (copy)"),
        number => format!("{short} (copy {number})"),
    });
    let mut names = std::iter::once(name.to_owned()).chain(copies);
    let free = names.find(|name| !taken.contains(name));
    Ok(free.unwrap_or_else(|| name.to_owned()))
}

/// `home`: the copy is in the same project.
fn copy(survey: &Survey, name: String, home: bool) -> SurveyChange {
    let mut questions = survey.questions().to_vec();
    for question in questions.iter_mut().filter_map(Value::as_object_mut) {
        question.remove("id");
    }
    let mut conditions = survey.conditions.clone();
    if let Some(Value::Object(conditions)) = &mut conditions
        && !home
    {
        for name in ["linkedFlagVariant", "actions", "events", "cancelEvents"] {
            conditions.remove(name);
        }
    }
    let targeting = survey.targeting_flag.as_ref().filter(|_| home);
    let repeats = survey.schedule.as_deref() == Some("recurring");
    SurveyChange {
        name: Some(name),
        description: Some(survey.description.clone()),
        r#type: Some(survey.r#type.clone()),
        questions: Some(Some(questions.into())),
        conditions: Some(conditions),
        appearance: Some(survey.appearance.clone()),
        translations: Some(survey.translations.clone()),
        base_language: Some(survey.base_language.clone()),
        form_content: Some(survey.form_content.clone()),
        linked_flag_id: home.then_some(survey.linked_flag_id),
        targeting_flag_filters: targeting.and_then(|flag| flag["filters"].as_object().cloned()),
        schedule: Some(survey.schedule.clone()),
        iteration_count: repeats.then_some(survey.iteration_count),
        iteration_frequency_days: repeats.then_some(survey.iteration_frequency_days),
        repeat_until_stopped: repeats.then_some(survey.repeat_until_stopped),
        responses_limit: Some(survey.responses_limit),
        enable_partial_responses: survey.enable_partial_responses,
        enable_iframe_embedding: Some(survey.enable_iframe_embedding),
        response_sampling_limit: Some(survey.response_sampling_limit),
        response_sampling_interval: Some(survey.response_sampling_interval),
        response_sampling_interval_type: Some(survey.response_sampling_interval_type.clone()),
        ..SurveyChange::default()
    }
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(default)]
struct StatsQuery {
    /// A time, or a relative date such as `-7d`.
    date_from: Option<String>,
    date_to: Option<String>,
    /// Leaves out archived answers.
    exclude_archived: Option<bool>,
    /// Also counts the answers to each question.
    include_per_question_stats: Option<bool>,
    /// Also counts the events of each day.
    include_days: Option<bool>,
    /// Only for one survey. Property filters as in insights, as JSON: a list or a group.
    properties: Option<String>,
    /// Only for one survey. Filters on answers, as a JSON list of
    /// `{"question_id": "…", "operator": "exact", "value": ["…"]}`. What is no answer still
    /// counts.
    answers: Option<String>,
}

/// Adds the filters of a request to a window.
async fn filtered(
    context: &Context,
    team: TeamId,
    survey: &Survey,
    mut window: Window,
    (properties, answers): (Option<&str>, Option<&str>),
) -> Result<Window, ApiError> {
    if let Some(answers) = answers.filter(|answers| !answers.is_empty()) {
        window.answers = AnswerFilter::read(survey, answers)?;
    }
    let Some(properties) = properties.filter(|properties| !properties.is_empty()) else {
        return Ok(window);
    };
    let properties = serde_json::from_str(properties)
        .map_err(|error| ApiError::invalid("properties", error.to_string()))?;
    window
        .with_properties(context, team, survey.id, properties)
        .await
}

async fn archived(
    context: &Context,
    team: TeamId,
    survey: Option<Uuid>,
) -> Result<Vec<Uuid>, ApiError> {
    let archived = "SELECT response_uuid FROM survey_response_archives \
                    WHERE team_id = $1 AND ($2::uuid IS NULL OR survey_id = $2)";
    let archived = sqlx::query_scalar(archived).bind(team).bind(survey);
    Ok(archived.fetch_all(&context.postgres).await?)
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(default)]
struct CountQuery {
    exclude_archived: Option<bool>,
    /// Ids with commas.
    survey_ids: Option<String>,
}

/// Counts the answers of each survey. Surveys without any are left out.
#[utoipa::path(get, path = "/api/projects/{team_id}/surveys/responses_count",
    operation_id = "countSurveyResponses", tag = TAG,
    params(("team_id" = i64, Path), CountQuery),
    responses((status = 200, body = HashMap<Uuid, i64>)))]
async fn responses_count(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<CountQuery>,
    headers: HeaderMap,
) -> Result<Json<HashMap<Uuid, i64>>, ApiError> {
    let team = access(&context, &headers, team, false).await?.team.id;
    let wanted = ids(query.survey_ids.as_deref(), "survey_ids")?;
    let left_out = match query.exclude_archived {
        Some(true) => archived(&context, team, None).await?,
        _ => vec![],
    };
    let window = Window {
        archived: left_out,
        ..Window::default()
    };
    Ok(Json(
        results::counts(&context, team, wanted.as_deref(), &window).await?,
    ))
}

#[derive(Debug, Serialize, ToSchema)]
struct GlobalStats {
    stats: results::Stats,
    rates: results::Rates,
}

/// Counts the events of all surveys that are not archived.
#[utoipa::path(get, path = "/api/projects/{team_id}/surveys/stats",
    operation_id = "getSurveysStats", tag = TAG, params(("team_id" = i64, Path), StatsQuery),
    responses((status = 200, body = GlobalStats)))]
async fn all_stats(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<StatsQuery>,
    headers: HeaderMap,
) -> Result<Json<GlobalStats>, ApiError> {
    let team = access(&context, &headers, team, false).await?.team;
    let window = Window::parse(&team, query.date_from.as_deref(), query.date_to.as_deref())?;
    let counted = "SELECT id FROM surveys WHERE team_id = $1 AND NOT archived \
                   AND deleted_at IS NULL";
    let surveys: Vec<Uuid> = sqlx::query_scalar(counted)
        .bind(team.id)
        .fetch_all(&context.postgres)
        .await?;
    let (stats, rates) = results::stats(&context, team.id, &window, &surveys).await?;
    Ok(Json(GlobalStats { stats, rates }))
}

#[derive(Debug, Serialize, ToSchema)]
struct SurveyStats {
    survey_id: Uuid,
    start_date: Option<DateTime<Utc>>,
    end_date: Option<DateTime<Utc>>,
    stats: results::Stats,
    rates: results::Rates,
    #[serde(skip_serializing_if = "Option::is_none")]
    per_question_stats: Option<Vec<results::QuestionStats>>,
    /// Only days with events, the oldest first.
    #[serde(skip_serializing_if = "Option::is_none")]
    days: Option<Vec<results::Day>>,
}

/// Counts the events of a survey.
#[utoipa::path(get, path = "/api/projects/{team_id}/surveys/{id}/stats",
    operation_id = "getSurveyStats", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), StatsQuery),
    responses((status = 200, body = SurveyStats)))]
async fn stats(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    QueryOf(query): QueryOf<StatsQuery>,
    headers: HeaderMap,
) -> Result<Json<SurveyStats>, ApiError> {
    let team = access(&context, &headers, team, false).await?.team;
    let survey = read(&context, team.id, id).await?;
    let window = Window::parse(&team, query.date_from.as_deref(), query.date_to.as_deref())?;
    let mut window = window.of(&survey);
    if query.exclude_archived == Some(true) {
        window.archived = archived(&context, team.id, Some(id)).await?;
    }
    let filters = (query.properties.as_deref(), query.answers.as_deref());
    let window = filtered(&context, team.id, &survey, window, filters).await?;
    let questions = async {
        match query.include_per_question_stats {
            Some(true) => results::questions(&context, team.id, &window, &survey)
                .await
                .map(Some),
            _ => Ok(None),
        }
    };
    let days = async {
        match query.include_days {
            Some(true) => results::days(&context, &team, &window, id).await.map(Some),
            _ => Ok(None),
        }
    };
    let wanted = [id];
    let ((stats, rates), per_question_stats, days) = tokio::try_join!(
        results::stats(&context, team.id, &window, &wanted),
        questions,
        days
    )?;
    Ok(Json(SurveyStats {
        survey_id: id,
        start_date: survey.start_date,
        end_date: survey.end_date,
        stats,
        rates,
        per_question_stats,
        days,
    }))
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(default)]
struct ResponsesQuery {
    /// A time, or a relative date such as `-7d`.
    since: Option<String>,
    until: Option<String>,
    /// Only responses with an answer to this question, and only that answer.
    question_id: Option<String>,
    /// Needs `question_id`, as does `score_gte`.
    score_lte: Option<f64>,
    score_gte: Option<f64>,
    exclude_archived: Option<bool>,
    /// Property filters as in insights, as JSON: a list or a group.
    properties: Option<String>,
    /// Filters on answers, as a JSON list of
    /// `{"question_id": "…", "operator": "exact", "value": ["…"]}`.
    answers: Option<String>,
    /// 1 to 500, or 100.
    limit: Option<usize>,
    offset: Option<usize>,
}

#[derive(Debug, Serialize, ToSchema)]
struct ResponsesPage {
    results: Vec<results::Response>,
    has_more: bool,
    limit: usize,
    offset: usize,
}

/// Which responses somebody asks for.
struct Wanted {
    team: TeamId,
    survey: Survey,
    window: Window,
    archived: Vec<Uuid>,
    selection: Selection,
}

/// Reading what people wrote also needs the scope for queries.
async fn wanted_responses(
    context: &Context,
    headers: &HeaderMap,
    (team, id): (i64, Uuid),
    query: ResponsesQuery,
    max: usize,
) -> Result<Wanted, ApiError> {
    let access = access(context, headers, team, false).await?;
    context
        .auth
        .team(headers, access.team.id, Scope::read("query"))
        .await?;
    let team = access.team;
    let survey = read(context, team.id, id).await?;
    if query.question_id.is_none() && (query.score_lte.is_some() || query.score_gte.is_some()) {
        return Err(ApiError::invalid(
            "question_id",
            "A score needs the id of its question.",
        ));
    }
    let window = Window::parse(&team, query.since.as_deref(), query.until.as_deref())?;
    let mut window = window.of(&survey);
    let archived = archived(context, team.id, Some(id)).await?;
    if query.exclude_archived == Some(true) {
        window.archived.clone_from(&archived);
    }
    let filters = (query.properties.as_deref(), query.answers.as_deref());
    let window = filtered(context, team.id, &survey, window, filters).await?;
    let selection = Selection {
        question: query.question_id,
        score_lte: query.score_lte,
        score_gte: query.score_gte,
        // An export has all, a list a page.
        limit: query
            .limit
            .unwrap_or(if max > 500 { max } else { 100 })
            .clamp(1, max),
        offset: query.offset.unwrap_or(0),
        ..Selection::default()
    };
    Ok(Wanted {
        team: team.id,
        survey,
        window,
        archived,
        selection,
    })
}

/// Lists the responses, the newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/surveys/{id}/responses",
    operation_id = "listSurveyResponses", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), ResponsesQuery),
    responses((status = 200, body = ResponsesPage)))]
async fn responses(
    State(context): State<Context>,
    Params(params): Params<(i64, Uuid)>,
    QueryOf(query): QueryOf<ResponsesQuery>,
    headers: HeaderMap,
) -> Result<Json<ResponsesPage>, ApiError> {
    let wanted = wanted_responses(&context, &headers, params, query, 500).await?;
    let Wanted {
        team,
        survey,
        window,
        archived,
        selection,
    } = &wanted;
    let (results, has_more) =
        results::responses(&context, *team, window, survey, archived, selection).await?;
    Ok(Json(ResponsesPage {
        results,
        has_more,
        limit: selection.limit,
        offset: selection.offset,
    }))
}

/// The newest 50,000 responses as CSV, with a column for each question.
#[utoipa::path(get, path = "/api/projects/{team_id}/surveys/{id}/responses/export",
    operation_id = "exportSurveyResponses", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), ResponsesQuery),
    responses((status = 200, body = String, content_type = "text/csv")))]
async fn export(
    State(context): State<Context>,
    Params(params): Params<(i64, Uuid)>,
    QueryOf(query): QueryOf<ResponsesQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let Wanted {
        team,
        survey,
        window,
        archived,
        selection,
    } = wanted_responses(&context, &headers, params, query, MAX_EXPORT).await?;
    let csv = results::export(&context, team, &window, &survey, &archived, selection).await?;
    let name = format!("attachment; filename=\"survey-{}.csv\"", survey.id);
    let headers = [
        (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
        (header::CONTENT_DISPOSITION, name),
    ];
    Ok((headers, csv).into_response())
}

async fn set_archived(
    context: &Context,
    headers: &HeaderMap,
    (team, id, response): (i64, Uuid, Uuid),
    archive: bool,
) -> Result<Json<u16>, ApiError> {
    let access = access(context, headers, team, true).await?;
    let mut transaction = context.postgres.begin().await?;
    let survey = record::find(&mut transaction, access.team.id, id).await?;
    let statement = match archive {
        true => {
            "INSERT INTO survey_response_archives (team_id, survey_id, response_uuid) \
             VALUES ($1, $2, $3) ON CONFLICT DO NOTHING"
        }
        false => {
            "DELETE FROM survey_response_archives \
             WHERE team_id = $1 AND survey_id = $2 AND response_uuid = $3"
        }
    };
    let statement = sqlx::query(statement)
        .bind(access.team.id)
        .bind(id)
        .bind(response);
    let done = statement.execute(&mut *transaction).await?;
    if done.rows_affected() > 0 {
        let action = if archive {
            "response_archived"
        } else {
            "response_unarchived"
        };
        let user: Option<UserId> = access.user_id;
        record::log(&mut transaction, &access.team, user, &survey, action, &[]).await?;
    }
    transaction.commit().await?;
    Ok(Json(200))
}

/// Leaves a response out of the results.
#[utoipa::path(post,
    path = "/api/projects/{team_id}/surveys/{id}/responses/{response_id}/archive",
    operation_id = "archiveSurveyResponse", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), ("response_id" = Uuid, Path)),
    responses((status = 200, body = u16)))]
async fn archive_response(
    State(context): State<Context>,
    Params(params): Params<(i64, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<u16>, ApiError> {
    set_archived(&context, &headers, params, true).await
}

/// Counts an archived response again.
#[utoipa::path(post,
    path = "/api/projects/{team_id}/surveys/{id}/responses/{response_id}/unarchive",
    operation_id = "unarchiveSurveyResponse", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), ("response_id" = Uuid, Path)),
    responses((status = 200, body = u16)))]
async fn unarchive_response(
    State(context): State<Context>,
    Params(params): Params<(i64, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<u16>, ApiError> {
    set_archived(&context, &headers, params, false).await
}

/// Lists the ids of the archived responses.
#[utoipa::path(get, path = "/api/projects/{team_id}/surveys/{id}/archived-response-uuids",
    operation_id = "listArchivedSurveyResponses", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = Vec<Uuid>)))]
async fn archived_responses(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<Vec<Uuid>>, ApiError> {
    let team = access(&context, &headers, team, false).await?.team.id;
    read(&context, team, id).await?;
    Ok(Json(archived(&context, team, Some(id)).await?))
}

/// Lists the texts of all questions by id, to read `$survey_response_<id>`.
#[utoipa::path(get, path = "/api/projects/{team_id}/surveys/question_labels",
    operation_id = "listSurveyQuestionLabels", tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Object)))]
async fn question_labels(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let team = access(&context, &headers, team, false).await?.team.id;
    let surveys: Vec<(Uuid, String, Option<Value>)> = sqlx::query_as(
        "SELECT id, name, questions FROM surveys \
             WHERE team_id = $1 AND deleted_at IS NULL ORDER BY id",
    )
    .bind(team)
    .fetch_all(&context.postgres)
    .await?;
    let mut labels = Vec::new();
    for (survey, name, questions) in &surveys {
        let questions = questions.as_ref().and_then(Value::as_array);
        for (index, question) in questions.into_iter().flatten().enumerate() {
            if let Some(id) = question["id"].as_str() {
                labels.push(json!({
                    "question_id": id,
                    "question_text": question["question"].as_str().unwrap_or_default(),
                    "question_index": index,
                    "survey_id": survey,
                    "survey_name": name,
                }));
            }
        }
    }
    Ok(Json(json!({"labels": labels})))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct ActivityQuery {
    /// Entries per page, at most 100.
    limit: Option<i64>,
    /// Starts at 1.
    page: Option<i64>,
}

async fn changes(
    context: &Context,
    headers: &HeaderMap,
    team: i64,
    survey: Option<Uuid>,
    query: ActivityQuery,
) -> Result<Json<Value>, ApiError> {
    let team = access(context, headers, team, false).await?.team;
    let limit = query.limit.unwrap_or(10).clamp(1, 100);
    let page = query.page.unwrap_or(1).clamp(1, 100_000);
    let rows: Vec<(Value, i64)> = sqlx::query_as(
        "SELECT jsonb_build_object('id', a.id::text, 'activity', a.action, 'scope', a.scope, \
           'item_id', a.item_id, 'detail', a.detail, 'created_at', a.created_at, 'user', \
           (SELECT jsonb_build_object('id', u.id, 'uuid', u.uuid, 'first_name', u.name, \
             'last_name', '', 'email', u.email) FROM users u WHERE u.id = a.user_id)), \
           count(*) OVER () \
         FROM activity_log a WHERE a.organization_id = $1 AND a.team_id = $2 \
         AND a.scope = 'Survey' AND ($3::text IS NULL OR a.item_id = $3) \
         ORDER BY a.id DESC LIMIT $4 OFFSET $5",
    )
    .bind(team.organization_id)
    .bind(team.id)
    .bind(survey.map(|id| id.to_string()))
    .bind(limit)
    .bind((page - 1) * limit)
    .fetch_all(&context.postgres)
    .await?;
    let total = rows.first().map_or(0, |row| row.1);
    let link = |page: i64| format!("?limit={limit}&page={page}");
    Ok(Json(json!({
        "results": rows.into_iter().map(|row| row.0).collect::<Vec<_>>(),
        "next": (page * limit < total).then(|| link(page + 1)),
        "previous": (page > 1).then(|| link(page - 1)),
        "total_count": total,
    })))
}

/// Lists the changes of all surveys, the newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/surveys/activity",
    operation_id = "listSurveysActivity", tag = TAG,
    params(("team_id" = i64, Path), ActivityQuery), responses((status = 200, body = Object)))]
async fn all_activity(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ActivityQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    changes(&context, &headers, team, None, query).await
}

/// Lists the changes of a survey, also of a deleted one.
#[utoipa::path(get, path = "/api/projects/{team_id}/surveys/{id}/activity",
    operation_id = "listSurveyActivity", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path), ActivityQuery),
    responses((status = 200, body = Object)))]
async fn activity(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    QueryOf(query): QueryOf<ActivityQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    changes(&context, &headers, team, Some(id), query).await
}
