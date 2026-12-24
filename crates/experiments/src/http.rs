//! The API of experiments, with the paths and shapes of PostHog.

use app_core::activity::{self, Entry};
use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::http::check_room;
use app_core::ids::TeamId;
use app_flags::api::{Input, Page, PageQuery, Params, QueryOf, with_slash};
use app_flags::record::{ActivityPage, ActivityQuery, activity_of};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse as _, Response};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::change::{Copying, Ending, ExperimentChange, Shipping, Work};
use crate::health::Health;
use crate::record::{COLUMNS, Experiment, ExperimentView, show};
use crate::results::Subject;
use crate::{history, holdouts, planning, shared_metrics};

const TAG: &str = "experiments";

pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for endpoints in [
        routes!(list, create),
        // Before the experiment with an id, since these are no ids.
        routes!(matching_ids),
        routes!(bulk_update_tags),
        routes!(stats),
        routes!(calculate_running_time),
        routes!(get, update, delete),
        routes!(launch),
        routes!(pause),
        routes!(resume),
        routes!(end),
        routes!(freeze_exposure),
        routes!(unfreeze_exposure),
        routes!(timeseries_results),
        routes!(recalculate_timeseries),
        routes!(health),
        routes!(session_event_deltas),
        routes!(ship_variant),
        routes!(archive),
        routes!(unarchive),
        routes!(reset),
        routes!(duplicate),
        routes!(copy_to_project),
        routes!(activity),
        routes!(holdouts::list, holdouts::create),
        routes!(holdouts::get, holdouts::update, holdouts::delete),
        routes!(shared_metrics::list, shared_metrics::create),
        routes!(
            shared_metrics::get,
            shared_metrics::update,
            shared_metrics::delete
        ),
    ] {
        router = with_slash(router, endpoints);
    }
    router
}

pub async fn access(
    context: &Context,
    headers: &HeaderMap,
    team: i64,
    write: bool,
) -> Result<TeamAccess, ApiError> {
    let object = "experiment";
    let scope = Scope { object, write };
    context.auth.team(headers, TeamId(team), scope).await
}

/// For objects whose log only says that they changed.
pub async fn log(
    db: &mut PgConnection,
    access: &TeamAccess,
    scope: &str,
    id: i64,
    action: &str,
    name: Option<&str>,
) -> Result<(), ApiError> {
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope,
        item: &id.to_string(),
        action,
        detail: json!({"name": name, "changes": []}),
    };
    Ok(activity::record(db, entry).await?)
}

/// The body of an action. None at all is an empty one.
fn body<T: DeserializeOwned + Default>(bytes: &Bytes) -> Result<T, ApiError> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(T::default());
    }
    check_room(None, bytes)?;
    serde_json::from_slice(bytes).map_err(|error| ApiError::Invalid {
        code: "parse_error",
        detail: format!("JSON parse error - {error}"),
        attr: None,
    })
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    /// In the name or the key of the flag.
    search: Option<String>,
    /// `draft`, `running`, `paused`, `exposure_frozen`, `stopped` or `all`.
    status: Option<String>,
    /// Without it, archived experiments are left out.
    archived: Option<bool>,
    /// Ids of users, with commas or as a JSON list.
    created_by_id: Option<String>,
    feature_flag_id: Option<i64>,
    /// Experiments with one of these tags. A JSON list.
    tags: Option<String>,
    /// Experiments with one of these tags are left out. A JSON list.
    excluded_tags: Option<String>,
    /// `name`, `created_at`, `updated_at`, `start_date`, `end_date`, `duration`,
    /// `status`, `conclusion` or `created_by`, with `-` for the reverse order.
    order: Option<String>,
}

/// Which experiments a list is about.
struct Chosen {
    /// With `$1` to `$7` for [`bind`].
    condition: String,
    creators: Option<Vec<i64>>,
    search: Option<String>,
    archived: bool,
    flag: Option<i64>,
    tags: Option<Vec<String>>,
    excluded_tags: Option<Vec<String>>,
}

/// An empty list is none.
fn tags(text: Option<&str>, attr: &str) -> Result<Option<Vec<String>>, ApiError> {
    let tags = text.map(serde_json::from_str::<Vec<String>>).transpose();
    let tags = tags.map_err(|_| ApiError::invalid(attr, "A JSON list of names is needed."))?;
    let tags = tags.map(|tags| crate::change::tags(&tags)).transpose()?;
    Ok(tags.filter(|tags| !tags.is_empty()))
}

macro_rules! bind {
    ($query:expr, $access:expr, $chosen:expr) => {
        $query
            .bind($access.team.id)
            .bind($chosen.archived)
            .bind(&$chosen.search)
            .bind(&$chosen.creators)
            .bind($chosen.flag)
            .bind(&$chosen.tags)
            .bind(&$chosen.excluded_tags)
    };
}

impl Chosen {
    fn new(query: &ListQuery) -> Result<Self, ApiError> {
        const FROZEN: &str = "(SELECT f.filters @? '$.groups[*]' AND NOT f.filters @? \
            '$.groups[*] ? (!(@.exposure_frozen == true))' FROM feature_flags f \
            WHERE f.id = experiments.feature_flag_id)";
        const FLAG: &str = "(SELECT f.active FROM feature_flags f \
            WHERE f.id = experiments.feature_flag_id)";
        let running = "start_date IS NOT NULL AND end_date IS NULL";
        let status = match query.status.as_deref().map(str::to_lowercase).as_deref() {
            None | Some("" | "all") => "true".to_owned(),
            Some("draft") => "start_date IS NULL".into(),
            Some("running") => format!("{running} AND {FLAG} AND NOT {FROZEN}"),
            Some("exposure_frozen") => format!("{running} AND {FLAG} AND {FROZEN}"),
            Some("paused") => format!("{running} AND NOT {FLAG}"),
            Some("stopped" | "complete") => "end_date IS NOT NULL".into(),
            Some(_) => return Err(ApiError::invalid("status", "This is not a status.")),
        };
        let creators = query.created_by_id.as_deref().map(|text| {
            let text = text.trim().trim_matches(['[', ']']);
            let ids = text.split(',').map(|id| id.trim().trim_matches('"'));
            ids.filter(|id| !id.is_empty())
                .map(str::parse)
                .collect::<Result<Vec<i64>, _>>()
        });
        let creators = creators
            .transpose()
            .map_err(|_| ApiError::invalid("created_by_id", "A list of ids is needed."))?;
        let search = query.search.clone().filter(|text| !text.trim().is_empty());
        let chosen = format!(
            "team_id = $1 AND deleted_at IS NULL AND archived = $2 \
             AND ($3::text IS NULL OR strpos(lower(name), lower($3)) > 0 OR EXISTS (\
                SELECT FROM feature_flags f WHERE f.id = experiments.feature_flag_id \
                AND strpos(lower(f.key), lower($3)) > 0)) \
             AND ($4::bigint[] IS NULL OR created_by = ANY($4)) \
             AND ($5::bigint IS NULL OR feature_flag_id = $5) \
             AND ($6::text[] IS NULL OR tags && $6) \
             AND ($7::text[] IS NULL OR NOT tags && $7) AND {status}"
        );
        Ok(Self {
            condition: chosen,
            creators,
            search,
            archived: query.archived.unwrap_or(false),
            flag: query.feature_flag_id,
            tags: tags(query.tags.as_deref(), "tags")?,
            excluded_tags: tags(query.excluded_tags.as_deref(), "excluded_tags")?,
        })
    }
}

/// Lists the experiments of a project.
#[utoipa::path(get, path = "/api/projects/{team_id}/experiments",
    operation_id = "listExperiments", tag = TAG, params(("team_id" = i64, Path), ListQuery),
    responses((status = 200, body = Page<ExperimentView>)))]
async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ListQuery>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<ExperimentView>>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let page = PageQuery::new(query.limit, query.offset)?;
    let chosen = Chosen::new(&query)?;
    let order = query.order.as_deref().filter(|order| !order.is_empty());
    let order = order.unwrap_or("-created_at");
    let (column, direction) = match order.strip_prefix('-') {
        Some(column) => (column, "DESC"),
        None => (order, "ASC"),
    };
    let sorted = match column {
        "name" => "lower(name)",
        "created_at" => "created_at",
        "updated_at" => "updated_at",
        "start_date" => "start_date",
        "end_date" => "end_date",
        "duration" => "coalesce(end_date, now()) - start_date",
        "status" => "(start_date IS NOT NULL)::int + (end_date IS NOT NULL)::int",
        "conclusion" => {
            "coalesce(array_position(ARRAY['won', 'lost', 'inconclusive', 'stopped_early', \
             'invalid'], conclusion), 6)"
        }
        "created_by" => {
            "(SELECT lower(coalesce(nullif(u.name, ''), u.email)) FROM users u \
             WHERE u.id = experiments.created_by)"
        }
        _ => {
            let detail = format!("Invalid order field: '{order}'");
            return Err(ApiError::invalid("order", detail));
        }
    };
    let count = format!(
        "SELECT count(*) FROM experiments WHERE {}",
        chosen.condition
    );
    // `created_by` in the rows is an object, and the condition is about the column.
    let rows = format!(
        "SELECT {COLUMNS} FROM experiments WHERE {} \
         ORDER BY {sorted} {direction} NULLS LAST, id DESC LIMIT $8 OFFSET $9",
        chosen.condition
    );
    let mut db = context.postgres.acquire().await?;
    let count: i64 = bind!(
        sqlx::query_scalar(sqlx::AssertSqlSafe(count)),
        access,
        chosen
    )
    .fetch_one(&mut *db)
    .await?;
    let rows: Vec<Experiment> = bind!(sqlx::query_as(sqlx::AssertSqlSafe(rows)), access, chosen)
        .bind(page.limit)
        .bind(page.offset)
        .fetch_all(&mut *db)
        .await?;
    let shown = show(&mut db, access.team.id, rows).await?;
    Ok(Json(page.answer(&context, &uri, count, shown)))
}
#[derive(Debug, Serialize, ToSchema)]
struct MatchingIds {
    ids: Vec<i64>,
    total: usize,
}

/// The ids of all experiments that fit the filters of the list, to change them together.
#[utoipa::path(get, path = "/api/projects/{team_id}/experiments/matching_ids",
    operation_id = "listMatchingExperimentIds", tag = TAG,
    params(("team_id" = i64, Path), ListQuery), responses((status = 200, body = MatchingIds)))]
async fn matching_ids(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ListQuery>,
    headers: HeaderMap,
) -> Result<Json<MatchingIds>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let chosen = Chosen::new(&query)?;
    let ids = format!(
        "SELECT id FROM experiments WHERE {} ORDER BY id",
        chosen.condition
    );
    let ids: Vec<i64> = bind!(sqlx::query_scalar(sqlx::AssertSqlSafe(ids)), access, chosen)
        .fetch_all(&context.postgres)
        .await?;
    let total = ids.len();
    Ok(Json(MatchingIds { ids, total }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum TagAction {
    Add,
    Remove,
    /// These instead of all others.
    Set,
}

#[derive(Debug, Deserialize, ToSchema)]
struct TagsChange {
    ids: Vec<i64>,
    action: TagAction,
    tags: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct Tagged {
    id: i64,
    /// All tags that it has now.
    tags: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct Untagged {
    id: i64,
    reason: &'static str,
}

#[derive(Debug, Serialize, ToSchema)]
struct TagsChanged {
    updated: Vec<Tagged>,
    skipped: Vec<Untagged>,
}

/// Changes the tags of many experiments.
#[utoipa::path(post, path = "/api/projects/{team_id}/experiments/bulk_update_tags",
    operation_id = "bulkUpdateExperimentTags", tag = TAG, params(("team_id" = i64, Path)),
    request_body = TagsChange, responses((status = 200, body = TagsChanged)))]
async fn bulk_update_tags(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(change): Input<TagsChange>,
) -> Result<Json<TagsChanged>, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    if change.ids.is_empty() || change.ids.len() > 500 {
        return Err(ApiError::invalid(
            "ids",
            "Between 1 and 500 ids are needed.",
        ));
    }
    let tags = crate::change::tags(&change.tags)?;
    if tags.is_empty() && change.action != TagAction::Set {
        let detail = "tags must not be empty for this action.";
        return Err(ApiError::invalid("tags", detail));
    }
    let mut ids = change.ids;
    ids.sort_unstable();
    ids.dedup();
    let mut work = Work::start(&context, &access.team, access.user_id).await?;
    let known: Vec<(i64, Vec<String>)> = sqlx::query_as(
        "SELECT id, tags FROM experiments \
         WHERE team_id = $1 AND id = ANY($2) AND deleted_at IS NULL ORDER BY id FOR UPDATE",
    )
    .bind(access.team.id)
    .bind(&ids)
    .fetch_all(&mut *work.db)
    .await?;
    let mut updated = Vec::with_capacity(known.len());
    for (id, before) in known {
        let mut next = before.clone();
        match change.action {
            TagAction::Set => next.clone_from(&tags),
            TagAction::Add => next.extend(tags.iter().cloned()),
            TagAction::Remove => next.retain(|tag| !tags.contains(tag)),
        }
        next.sort();
        next.dedup();
        if next != before {
            let change = ExperimentChange {
                tags: Some(next.clone()),
                ..ExperimentChange::default()
            };
            work.update(id, change).await?;
        }
        updated.push(Tagged { id, tags: next });
    }
    work.commit().await?;
    let is_known = |id: &i64| updated.iter().any(|tagged| tagged.id == *id);
    let skipped = ids.iter().filter(|id| !is_known(id)).map(|id| Untagged {
        id: *id,
        reason: "Not found or no edit access",
    });
    let skipped = skipped.collect();
    Ok(Json(TagsChanged { updated, skipped }))
}

/// How much a project experiments. Days are those of the project.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
struct Velocity {
    launched_last_30d: i64,
    launched_previous_30d: i64,
    /// Of the first number, compared with the second.
    #[sqlx(skip)]
    percent_change: f64,
    active_experiments: i64,
    completed_last_30d: i64,
}

/// Counts experiments that were started and ended.
#[utoipa::path(get, path = "/api/projects/{team_id}/experiments/stats",
    operation_id = "getExperimentStats", tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Velocity)))]
async fn stats(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Velocity>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let mut counts: Velocity = sqlx::query_as(
        "WITH days AS (SELECT (now() AT TIME ZONE $2)::date AS today), \
         dated AS (SELECT (start_date AT TIME ZONE $2)::date AS started, \
           (end_date AT TIME ZONE $2)::date AS ended FROM experiments \
           WHERE team_id = $1 AND deleted_at IS NULL AND NOT archived) \
         SELECT count(*) FILTER (WHERE started BETWEEN today - 30 AND today) \
             AS launched_last_30d, \
           count(*) FILTER (WHERE started >= today - 60 AND started < today - 30) \
             AS launched_previous_30d, \
           count(*) FILTER (WHERE started IS NOT NULL AND ended IS NULL) AS active_experiments, \
           count(*) FILTER (WHERE ended BETWEEN today - 30 AND today) AS completed_last_30d \
         FROM dated CROSS JOIN days",
    )
    .bind(access.team.id)
    .bind(&access.team.timezone)
    .fetch_one(&context.postgres)
    .await?;
    let (now, before) = (counts.launched_last_30d, counts.launched_previous_30d);
    counts.percent_change = match before {
        0 if now > 0 => 100.0,
        0 => 0.0,
        _ => ((now - before) as f64 / before as f64 * 1000.0).round_ties_even() / 10.0,
    };
    Ok(Json(counts))
}

/// How many people an experiment needs, and for how long it must run. Changes nothing.
#[utoipa::path(post, path = "/api/projects/{team_id}/experiments/calculate_running_time",
    operation_id = "calculateExperimentRunningTime", tag = TAG,
    params(("team_id" = i64, Path)), request_body = planning::Plan,
    responses((status = 200, body = planning::Estimate)))]
async fn calculate_running_time(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(plan): Input<planning::Plan>,
) -> Result<Json<planning::Estimate>, ApiError> {
    access(&context, &headers, team, false).await?;
    planning::estimate(&plan).map(Json)
}

/// Creates an experiment, and its flag if there is none with the key.
#[utoipa::path(post, path = "/api/projects/{team_id}/experiments",
    operation_id = "createExperiment", tag = TAG, params(("team_id" = i64, Path)),
    request_body = ExperimentChange, responses((status = 201, body = ExperimentView)))]
async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(change): Input<ExperimentChange>,
) -> Result<(StatusCode, Json<ExperimentView>), ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let mut work = Work::start(&context, &access.team, access.user_id).await?;
    let id = work.create(change).await?;
    Ok((StatusCode::CREATED, Json(work.finish(id).await?)))
}

/// Returns an experiment.
#[utoipa::path(get, path = "/api/projects/{team_id}/experiments/{id}",
    operation_id = "getExperiment", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = ExperimentView)))]
async fn get(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<ExperimentView>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let mut db = context.postgres.acquire().await?;
    let found = Experiment::find(&mut db, access.team.id, id, false).await?;
    if found.deleted {
        return Err(ApiError::NotFound);
    }
    let shown = show(&mut db, access.team.id, vec![found]).await?;
    shown.into_iter().next().map(Json).ok_or(ApiError::NotFound)
}

/// Changes an experiment. `deleted` deletes and restores it.
#[utoipa::path(patch, path = "/api/projects/{team_id}/experiments/{id}",
    operation_id = "updateExperiment", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = ExperimentChange,
    responses((status = 200, body = ExperimentView), (status = 409)))]
async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(change): Input<ExperimentChange>,
) -> Result<Response, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let mut work = Work::start(&context, &access.team, access.user_id).await?;
    if let Err(error) = work.update(id, change).await {
        return match work.conflict {
            // It says more than other errors, so that clients can merge by themselves.
            Some(body) => Ok((StatusCode::CONFLICT, Json(body)).into_response()),
            None => Err(error),
        };
    }
    Ok(Json(work.finish(id).await?).into_response())
}

/// Not allowed, as in PostHog: an experiment is deleted by changing `deleted`.
#[utoipa::path(delete, path = "/api/projects/{team_id}/experiments/{id}",
    operation_id = "deleteExperiment", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), responses((status = 405)))]
async fn delete() -> (StatusCode, Json<Value>) {
    let detail = "Hard delete of this model is not allowed. Use a patch API call to set \
                  \"deleted\" to true";
    let body = json!({
        "type": "invalid_request", "code": "method_not_allowed", "detail": detail, "attr": null,
    });
    (StatusCode::METHOD_NOT_ALLOWED, Json(body))
}

/// An action on one experiment, which gives its new state.
macro_rules! action {
    ($(#[$doc:meta])* $name:ident, $path:literal, $operation:literal, $input:ty,
     |$work:ident, $id:ident, $body:ident| $act:expr) => {
        $(#[$doc])*
        #[utoipa::path(post, path = $path, operation_id = $operation, tag = TAG,
            params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = $input,
            responses((status = 200, body = ExperimentView)))]
        async fn $name(
            State(context): State<Context>,
            Params((team, $id)): Params<(i64, i64)>,
            headers: HeaderMap,
            bytes: Bytes,
        ) -> Result<Json<ExperimentView>, ApiError> {
            let access = access(&context, &headers, team, true).await?;
            let $body: $input = body(&bytes)?;
            let mut $work = Work::start(&context, &access.team, access.user_id).await?;
            $act.await?;
            Ok(Json($work.finish($id).await?))
        }
    };
}

/// For actions without settings. What clients send anyway is ignored.
#[derive(Debug, Default, Deserialize, ToSchema)]
struct Nothing {}

action!(
    /// Starts a draft, and enables its flag.
    launch,
    "/api/projects/{team_id}/experiments/{id}/launch",
    "launchExperiment",
    Nothing,
    |work, id, _body| work.launch(id)
);
action!(
    /// Disables the flag of a running experiment.
    pause,
    "/api/projects/{team_id}/experiments/{id}/pause",
    "pauseExperiment",
    Nothing,
    |work, id, _body| work.pause(id, true)
);
action!(
    /// Enables the flag of a paused experiment.
    resume,
    "/api/projects/{team_id}/experiments/{id}/resume",
    "resumeExperiment",
    Nothing,
    |work, id, _body| work.pause(id, false)
);
action!(
    /// Ends an experiment. Its flag does not change.
    end,
    "/api/projects/{team_id}/experiments/{id}/end",
    "endExperiment",
    Ending,
    |work, id, ending| work.end(id, ending)
);
action!(
    /// Makes an experiment a draft again, so that it can be repeated.
    reset,
    "/api/projects/{team_id}/experiments/{id}/reset",
    "resetExperiment",
    Nothing,
    |work, id, _body| work.reset(id)
);
action!(
    /// Brings an archived experiment back, and its flag if it was archived with it.
    unarchive,
    "/api/projects/{team_id}/experiments/{id}/unarchive",
    "unarchiveExperiment",
    Nothing,
    |work, id, _body| work.unarchive(id)
);

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
struct Archiving {
    /// Disables and archives the flag too, even if it is enabled.
    disable_feature_flag: bool,
}

action!(
    /// Archives an experiment that has ended.
    archive,
    "/api/projects/{team_id}/experiments/{id}/archive",
    "archiveExperiment",
    Archiving,
    |work, id, archiving| work.archive(id, archiving.disable_feature_flag)
);

action!(
    /// Lets new people into a frozen experiment again.
    unfreeze_exposure,
    "/api/projects/{team_id}/experiments/{id}/unfreeze_exposure",
    "unfreezeExperimentExposure",
    Nothing,
    |work, id, _body| work.unfreeze(id)
);

/// Keeps new people out of a running experiment. Those who take part keep their variants,
/// and what they do still counts.
#[utoipa::path(post, path = "/api/projects/{team_id}/experiments/{id}/freeze_exposure",
    operation_id = "freezeExperimentExposure", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = ExperimentView)))]
async fn freeze_exposure(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<ExperimentView>, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    Work::freeze(&context, &access.team, access.user_id, id).await?;
    let work = Work::start(&context, &access.team, access.user_id).await?;
    Ok(Json(work.finish(id).await?))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct MetricQuery {
    /// `uuid` of a metric of the experiment, or of a shared one.
    metric_uuid: Option<String>,
}

/// The results of a metric for each day since the start.
#[utoipa::path(get, path = "/api/projects/{team_id}/experiments/{id}/timeseries_results",
    operation_id = "getExperimentTimeseries", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path), MetricQuery),
    responses((status = 200, body = history::Timeseries)))]
async fn timeseries_results(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    QueryOf(query): QueryOf<MetricQuery>,
    headers: HeaderMap,
) -> Result<Json<history::Timeseries>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let subject = Subject::load(&context, &access.team, id).await?;
    let metric = query.metric_uuid.filter(|metric| !metric.is_empty());
    let metric = metric.ok_or_else(|| {
        ApiError::invalid("metric_uuid", "metric_uuid query parameter is required")
    })?;
    history::timeseries(&context, &subject, &metric)
        .await
        .map(Json)
}

#[derive(Debug, Deserialize, ToSchema)]
struct Recalculating {
    /// Only its `uuid` is read.
    #[schema(value_type = Object)]
    metric: Value,
}

/// Calculates the results of a metric for all days. This runs in the background, and once.
#[utoipa::path(post, path = "/api/projects/{team_id}/experiments/{id}/recalculate_timeseries",
    operation_id = "recalculateExperimentTimeseries", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Recalculating,
    responses((status = 201, body = history::Recalculation),
        (status = 200, body = history::Recalculation, description = "It runs already.")))]
async fn recalculate_timeseries(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(body): Input<Recalculating>,
) -> Result<(StatusCode, Json<history::Recalculation>), ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let subject = Subject::load(&context, &access.team, id).await?;
    let metric = body.metric["uuid"].as_str().unwrap_or_default();
    let (run, is_known) = history::recalculate(&context, &subject, metric).await?;
    let status = match is_known {
        true => StatusCode::OK,
        false => StatusCode::CREATED,
    };
    Ok((status, Json(run)))
}

/// What is wrong with the settings of an experiment. The query for exposures has the
/// checks of who takes part.
#[utoipa::path(get, path = "/api/projects/{team_id}/experiments/{id}/health",
    operation_id = "getExperimentHealth", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Health)))]
async fn health(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<Health>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let subject = Subject::load(&context, &access.team, id).await?;
    crate::health::settings(&context, &subject).await.map(Json)
}

/// Which recordings are worth a look: what the people of one variant did more than the others.
/// Needs access to recordings as well.
#[utoipa::path(post, path = "/api/projects/{team_id}/experiments/{id}/session_event_deltas",
    operation_id = "compareExperimentSessions", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Object)))]
async fn session_event_deltas(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let replay = Scope::read("session_recording");
    context.auth.team(&headers, access.team.id, replay).await?;
    let mut subject = Subject::load(&context, &access.team, id).await?;
    crate::watching::deltas(&context, &mut subject)
        .await
        .map(Json)
}

/// Gives everybody one variant, and ends the experiment.
#[utoipa::path(post, path = "/api/projects/{team_id}/experiments/{id}/ship_variant",
    operation_id = "shipExperimentVariant", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Shipping,
    responses((status = 200, body = ExperimentView)))]
async fn ship_variant(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(shipping): Input<Shipping>,
) -> Result<Json<ExperimentView>, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let mut work = Work::start(&context, &access.team, access.user_id).await?;
    work.ship(id, shipping).await?;
    Ok(Json(work.finish(id).await?))
}

/// Makes a new draft with the same settings.
#[utoipa::path(post, path = "/api/projects/{team_id}/experiments/{id}/duplicate",
    operation_id = "duplicateExperiment", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Copying,
    responses((status = 201, body = ExperimentView)))]
async fn duplicate(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Result<(StatusCode, Json<ExperimentView>), ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let copying = body(&bytes)?;
    let mut work = Work::start(&context, &access.team, access.user_id).await?;
    let copy = work.copy(id, copying, &access.team).await?;
    Ok((StatusCode::CREATED, Json(work.finish(copy).await?)))
}

#[derive(Debug, Deserialize, ToSchema)]
struct CopyingTo {
    target_team_id: i64,
    #[serde(default)]
    name: Option<String>,
    /// Without one, the key of the source. A flag with the key is used if there is one.
    #[serde(default)]
    feature_flag_key: Option<String>,
}

/// Copies an experiment to another project, as a draft without its shared metrics.
#[utoipa::path(post, path = "/api/projects/{team_id}/experiments/{id}/copy_to_project",
    operation_id = "copyExperimentToProject", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = CopyingTo,
    responses((status = 201, body = ExperimentView)))]
async fn copy_to_project(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(copying): Input<CopyingTo>,
) -> Result<(StatusCode, Json<ExperimentView>), ApiError> {
    let source = access(&context, &headers, team, true).await?;
    let target = access(&context, &headers, copying.target_team_id, true).await?;
    if source.team.id == target.team.id {
        let detail = "Choose another project, or duplicate the experiment.";
        return Err(ApiError::invalid("target_team_id", detail));
    }
    let settings = Copying {
        name: copying.name,
        feature_flag_key: copying.feature_flag_key,
    };
    let mut work = Work::start(&context, &source.team, source.user_id).await?;
    let copy = work.copy(id, settings, &target.team).await?;
    drop(work);
    let work = Work::start(&context, &target.team, target.user_id).await?;
    Ok((StatusCode::CREATED, Json(work.finish(copy).await?)))
}

/// What happened to an experiment.
#[utoipa::path(get, path = "/api/projects/{team_id}/experiments/{id}/activity",
    operation_id = "getExperimentActivity", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path), ActivityQuery),
    responses((status = 200, body = ActivityPage)))]
async fn activity(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    QueryOf(query): QueryOf<ActivityQuery>,
    headers: HeaderMap,
) -> Result<Json<ActivityPage>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let scope = Scope::read("activity_log");
    context.auth.team(&headers, access.team.id, scope).await?;
    let mut db = context.postgres.acquire().await?;
    Experiment::find(&mut db, access.team.id, id, false).await?;
    drop(db);
    let page = activity_of(&context, &access.team, "Experiment", Some(id), &query).await?;
    Ok(Json(page))
}
