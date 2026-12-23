//! The API of experiments, with the paths and shapes of PostHog.

use app_core::activity::{self, Entry};
use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_flags::api::{Input, Page, PageQuery, Params, QueryOf, with_slash};
use app_flags::record::{ActivityPage, ActivityQuery, activity_of};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::change::{Copying, Ending, ExperimentChange, Shipping, Work};
use crate::record::{COLUMNS, Experiment, ExperimentView, show};
use crate::{holdouts, shared_metrics};

const TAG: &str = "experiments";

pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for endpoints in [
        routes!(list, create),
        routes!(get, update, delete),
        routes!(launch),
        routes!(pause),
        routes!(resume),
        routes!(end),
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
    /// `draft`, `running`, `paused`, `stopped` or `all`.
    status: Option<String>,
    /// Without it, archived experiments are left out.
    archived: Option<bool>,
    /// Ids of users, with commas or as a JSON list.
    created_by_id: Option<String>,
    feature_flag_id: Option<i64>,
    /// `name`, `created_at`, `updated_at`, `start_date`, `end_date`, `duration`,
    /// `status`, `conclusion` or `created_by`, with `-` for the reverse order.
    order: Option<String>,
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
    const FLAG: &str = "(SELECT f.active FROM feature_flags f \
        WHERE f.id = experiments.feature_flag_id)";
    let running = "start_date IS NOT NULL AND end_date IS NULL";
    let status = match query.status.as_deref().map(str::to_lowercase).as_deref() {
        None | Some("" | "all") => "true".to_owned(),
        Some("draft") => "start_date IS NULL".into(),
        Some("running") => format!("{running} AND {FLAG}"),
        Some("paused") => format!("{running} AND NOT {FLAG}"),
        Some("stopped" | "complete") => "end_date IS NOT NULL".into(),
        Some(_) => return Err(ApiError::invalid("status", "This is not a status.")),
    };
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
    let search = query.search.filter(|text| !text.trim().is_empty());
    let chosen = format!(
        "team_id = $1 AND deleted_at IS NULL AND archived = $2 \
         AND ($3::text IS NULL OR strpos(lower(name), lower($3)) > 0 OR EXISTS (\
            SELECT FROM feature_flags f WHERE f.id = experiments.feature_flag_id \
            AND strpos(lower(f.key), lower($3)) > 0)) \
         AND ($4::bigint[] IS NULL OR created_by = ANY($4)) \
         AND ($5::bigint IS NULL OR feature_flag_id = $5) AND {status}"
    );
    macro_rules! bind {
        ($query:expr) => {
            $query
                .bind(access.team.id)
                .bind(query.archived.unwrap_or(false))
                .bind(&search)
                .bind(&creators)
                .bind(query.feature_flag_id)
        };
    }
    let count = format!("SELECT count(*) FROM experiments WHERE {chosen}");
    // `created_by` in the rows is an object, and the condition is about the column.
    let rows = format!(
        "SELECT {COLUMNS} FROM experiments WHERE {chosen} \
         ORDER BY {sorted} {direction} NULLS LAST, id DESC LIMIT $6 OFFSET $7"
    );
    let mut db = context.postgres.acquire().await?;
    let count: i64 = bind!(sqlx::query_scalar(sqlx::AssertSqlSafe(count)))
        .fetch_one(&mut *db)
        .await?;
    let rows: Vec<Experiment> = bind!(sqlx::query_as(sqlx::AssertSqlSafe(rows)))
        .bind(page.limit)
        .bind(page.offset)
        .fetch_all(&mut *db)
        .await?;
    let shown = show(&mut db, access.team.id, rows).await?;
    Ok(Json(page.answer(&context, &uri, count, shown)))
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
) -> Result<Json<ExperimentView>, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let mut work = Work::start(&context, &access.team, access.user_id).await?;
    work.update(id, change).await?;
    Ok(Json(work.finish(id).await?))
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
    let source = access(&context, &headers, team, false).await?;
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
