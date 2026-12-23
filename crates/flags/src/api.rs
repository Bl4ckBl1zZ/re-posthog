//! The API to manage flags, in PostHog's format.

use std::collections::HashMap;

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::http::{Held, check_room};
use app_core::ids::TeamId;
use app_core::json::{too_large, weight};
use app_core::teams::Team;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, OriginalUri, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use futures::TryStreamExt;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use sqlx::types::Json as Stored;
use sqlx::{FromRow, Row};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::{OpenApiRouter, UtoipaMethodRouter};
use utoipa_axum::routes;

use crate::edit::{self, FlagChange};
use crate::record::{self, ActivityPage, ActivityQuery, FeatureFlag, Record, columns};
use crate::store::store;
use crate::{PAYLOAD_PURPOSE, early, model, people, schedule, turns};

const TAG: &str = "feature_flags";
const SCOPE: &str = "feature_flag";
/// As in PostHog.
const MAX_TARGETS: usize = 50;
const MAX_JSON_DEPTH: usize = 128;
/// For the filters of one page of flags, once they are read.
const MOST_SHOWN: usize = 32 << 20;

pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for endpoints in [
        routes!(list, create),
        routes!(get, update, delete),
        routes!(copy),
        routes!(activity),
        routes!(all_activity),
        routes!(people::user_blast_radius),
        routes!(people::test_evaluation),
        routes!(people::evaluation_reasons),
        routes!(schedule::list, schedule::create),
        routes!(schedule::get, schedule::update, schedule::delete),
        routes!(early::list, early::create),
        routes!(early::get, early::update, early::delete),
    ] {
        router = with_slash(router, endpoints);
    }
    router
}

/// PostHog's paths end with a slash, and its tools use them.
pub fn with_slash(
    router: OpenApiRouter<Context>,
    endpoints: UtoipaMethodRouter<Context>,
) -> OpenApiRouter<Context> {
    let path = endpoints
        .1
        .paths
        .keys()
        .next()
        .map(|path| format!("{path}/"));
    let methods = endpoints.2.clone();
    let router = router.routes(endpoints);
    match path {
        Some(path) => router.route(&path, methods),
        None => router,
    }
}

/// A JSON body. What is wrong with it is told in the usual format.
pub struct Input<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Input<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let invalid = |detail: String| ApiError::Invalid {
            code: "parse_error",
            detail,
            attr: None,
        };
        let held = request.extensions().get::<Held>().cloned();
        let body = Bytes::from_request(request, state).await;
        let body = body.map_err(|error| invalid(error.body_text()))?;
        check_room(held.as_ref(), &body)?;
        let value: Value = serde_json::from_slice(&body)
            .map_err(|error| invalid(format!("JSON parse error - {error}")))?;
        if !model::depth_within(&value, MAX_JSON_DEPTH) || has_null_character(&value) {
            return Err(invalid(
                "The JSON is nested too deeply or has null characters.".into(),
            ));
        }
        let value = T::deserialize(value).map_err(|error| invalid(error.to_string()))?;
        Ok(Self(value))
    }
}

/// Postgres cannot store them.
fn has_null_character(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains('\0'),
        Value::Array(items) => items.iter().any(has_null_character),
        Value::Object(items) => items
            .iter()
            .any(|(key, item)| key.contains('\0') || has_null_character(item)),
        _ => false,
    }
}

/// Path parameters. One of another form names nothing.
pub struct Params<T>(pub T);

impl<T: DeserializeOwned + Send, S: Send + Sync> FromRequestParts<S> for Params<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let path = Path::from_request_parts(parts, state).await;
        path.map(|Path(path)| Self(path))
            .map_err(|_| ApiError::NotFound)
    }
}

pub struct QueryOf<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequestParts<S> for QueryOf<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let query = Query::from_request_parts(parts, state).await;
        let query = query.map_err(|error| ApiError::invalid("query", error.body_text()))?;
        Ok(Self(query.0))
    }
}

/// One page of a list.
#[derive(Debug, Serialize, ToSchema)]
pub struct Page<T> {
    count: i64,
    /// Address of the next page.
    next: Option<String>,
    previous: Option<String>,
    results: Vec<T>,
}

pub struct PageQuery {
    pub limit: i64,
    pub offset: i64,
}

impl PageQuery {
    pub fn new(limit: Option<i64>, offset: Option<i64>) -> Result<Self, ApiError> {
        let offset = offset.unwrap_or(0);
        if !(0..=1_000_000_000).contains(&offset) {
            return Err(ApiError::invalid(
                "offset",
                "Must be between 0 and 1000000000.",
            ));
        }
        let limit = limit.filter(|limit| *limit > 0).unwrap_or(100).min(500);
        Ok(Self { limit, offset })
    }

    pub fn answer<T>(&self, context: &Context, uri: &Uri, count: i64, results: Vec<T>) -> Page<T> {
        let link = |offset: i64| {
            let address = format!("{}{uri}", context.config.public_url.trim_end_matches('/'));
            let mut address: reqwest::Url = address.parse().ok()?;
            let pairs = address.query_pairs().into_owned();
            let pairs: Vec<_> = pairs
                .filter(|(name, _)| name != "limit" && name != "offset")
                .collect();
            address.query_pairs_mut().clear().extend_pairs(pairs);
            address
                .query_pairs_mut()
                .append_pair("limit", &self.limit.to_string());
            if offset > 0 {
                address
                    .query_pairs_mut()
                    .append_pair("offset", &offset.to_string());
            }
            Some(address.to_string())
        };
        let next = self.offset + self.limit;
        Page {
            count,
            next: (next < count).then(|| link(next)).flatten(),
            previous: (self.offset > 0)
                .then(|| link((self.offset - self.limit).max(0)))
                .flatten(),
            results,
        }
    }
}

pub async fn access(
    context: &Context,
    headers: &HeaderMap,
    team: i64,
    write: bool,
) -> Result<TeamAccess, ApiError> {
    let scope = Scope {
        object: SCOPE,
        write,
    };
    context.auth.team(headers, TeamId(team), scope).await
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    /// In the key or the name. Spaces, `-` and `_` are the same.
    search: Option<String>,
    /// `true`, `false`, or `STALE`: enabled, 30 days old, and with one result for
    /// everybody.
    active: Option<String>,
    /// Without it, archived flags are left out.
    archived: Option<bool>,
    /// Only deleted flags.
    deleted: Option<bool>,
    /// `boolean`, `multivariant`, `experiment` or `remote_config`.
    r#type: Option<String>,
    /// Ids of users, with commas or as a JSON list.
    created_by_id: Option<String>,
    /// Ids of flags, with commas or as a JSON list.
    ids: Option<String>,
    key: Option<String>,
    evaluation_runtime: Option<String>,
    /// Flags with one of these tags. A JSON list.
    tags: Option<String>,
    /// `key`, `name`, `active`, `version`, `created_at` or `updated_at`, with `-` for
    /// the reverse order.
    order: Option<String>,
}

fn ids(text: Option<&str>, attr: &str) -> Result<Option<Vec<i64>>, ApiError> {
    let Some(text) = text.map(|text| text.trim().trim_matches(['[', ']'])) else {
        return Ok(None);
    };
    let items = text.split(',').map(|item| item.trim().trim_matches('"'));
    let ids = items
        .filter(|item| !item.is_empty())
        .map(str::parse)
        .collect::<Result<_, _>>();
    ids.map(Some)
        .map_err(|_| ApiError::invalid(attr, "A list of ids is needed."))
}

/// A Postgres pattern in which spaces, `-` and `_` are the same.
fn search_pattern(text: &str) -> Option<String> {
    const GAP: &str = "[-_[:space:]]";
    let is_gap = |c: char| c.is_whitespace() || c == '-' || c == '_';
    let escape = |text: &str| {
        let mut escaped = String::new();
        for character in text.chars() {
            if character.is_ascii_punctuation() {
                escaped.push('\\');
            }
            escaped.push(character);
        }
        escaped
    };
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let parts: Vec<_> = text
        .split(is_gap)
        .filter(|part| !part.is_empty())
        .map(escape)
        .collect();
    if parts.is_empty() {
        return Some(escape(text));
    }
    let edge = |matches: bool| if matches { GAP } else { "" };
    let (start, end) = (edge(text.starts_with(is_gap)), edge(text.ends_with(is_gap)));
    Some(format!("{start}{}{end}", parts.join(&format!("{GAP}*"))))
}

/// PostHog's condition for `active=STALE`.
const STALE: &str = "(active AND created_at < now() - interval '30 days' AND (filters = '{}' OR \
    EXISTS (SELECT FROM jsonb_path_query(filters, '$.groups[*]') AS condition \
      WHERE condition ->> 'rollout_percentage' = '100' \
      AND coalesce(nullif(condition -> 'properties', 'null'), '[]') = '[]' \
      AND (NOT jsonb_path_exists(filters, '$.multivariate.variants[*]') \
        OR jsonb_path_exists(filters, '$.multivariate.variants[*].rollout_percentage ? (@ == 100)') \
        OR condition ->> 'variant' IS NOT NULL))))";

// The `filters` of flags for which a page has no memory left are
// `{"$too_large_to_show": true}`. A single flag always has them. Sent back, that changes nothing.
/// Lists the feature flags of a project.
#[utoipa::path(get, path = "/api/projects/{team_id}/feature_flags",
    operation_id = "listFeatureFlags", tag = TAG, params(("team_id" = i64, Path), ListQuery),
    responses((status = 200, body = Page<FeatureFlag>)))]
async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ListQuery>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let page = PageQuery::new(query.limit, query.offset)?;
    if query
        .search
        .as_ref()
        .is_some_and(|search| search.chars().count() > 200)
    {
        return Err(ApiError::invalid(
            "search",
            "Search term cannot exceed 200 characters",
        ));
    }
    let deleted = query.deleted.unwrap_or(false);
    let archived = query.archived.or((!deleted).then_some(false));
    let stale = query.active.as_deref() == Some("STALE");
    let active = query.active.as_deref().filter(|_| !stale);
    let active = active.map(|active| active.eq_ignore_ascii_case("true"));
    let tags = match query
        .tags
        .as_deref()
        .map(serde_json::from_str::<Vec<String>>)
    {
        Some(Ok(tags)) if !tags.is_empty() => Some(
            tags.iter()
                .map(|tag| tag.trim().to_lowercase())
                .collect::<Vec<_>>(),
        ),
        Some(Err(_)) => return Err(ApiError::invalid("tags", "A JSON list of names is needed.")),
        _ => None,
    };
    let order = query.order.as_deref().unwrap_or("-created_at");
    let (column, direction) = match order.strip_prefix('-') {
        Some(column) => (column, "DESC"),
        None => (order, "ASC"),
    };
    let columns = [
        "key",
        "name",
        "active",
        "version",
        "created_at",
        "updated_at",
    ];
    if !columns.contains(&column) {
        return Err(ApiError::invalid(
            "order",
            "Flags cannot be sorted by this.",
        ));
    }
    let of_type = match query.r#type.as_deref() {
        None => "true",
        Some("boolean") => "NOT jsonb_path_exists(filters, '$.multivariate.variants[*]')",
        Some("multivariant") => "jsonb_path_exists(filters, '$.multivariate.variants[*]')",
        Some("remote_config") => "is_remote_configuration",
        Some("experiment") => {
            "EXISTS (SELECT FROM experiments e WHERE e.feature_flag_id = feature_flags.id \
             AND e.deleted_at IS NULL)"
        }
        Some(_) => return Err(ApiError::invalid("type", "This is not a type of flags.")),
    };
    let chosen = format!(
        "team_id = $1 AND (deleted_at IS NOT NULL) = $2 \
         AND ($3::boolean IS NULL OR (archived_at IS NOT NULL) = $3) \
         AND ($4::boolean IS NULL OR active = $4) \
         AND ($5::text IS NULL OR key ~* $5 OR name ~* $5) \
         AND ($6::bigint[] IS NULL OR created_by = ANY($6)) \
         AND ($7::bigint[] IS NULL OR id = ANY($7)) \
         AND ($8::text IS NULL OR lower(key) = lower($8)) \
         AND ($9::text IS NULL OR evaluation_runtime = $9) \
         AND ($10::text[] IS NULL OR tags && $10) \
         AND {of_type} AND (NOT $11 OR {STALE}) \
         AND NOT EXISTS (SELECT FROM surveys WHERE feature_flags.id \
           IN (targeting_flag_id, internal_targeting_flag_id))"
    );
    let count = format!("SELECT count(*) FROM feature_flags WHERE {chosen}");
    let rows = format!(
        concat!(
            "SELECT ",
            columns!(),
            " FROM feature_flags WHERE {} ORDER BY {} {}, id DESC LIMIT $12 OFFSET $13"
        ),
        chosen, column, direction
    );
    let search = query.search.as_deref().and_then(search_pattern);
    let created_by = ids(query.created_by_id.as_deref(), "created_by_id")?;
    let wanted = ids(query.ids.as_deref(), "ids")?;
    let key = query
        .key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty());
    macro_rules! bind {
        ($query:expr) => {
            $query
                .bind(access.team.id)
                .bind(deleted)
                .bind(archived)
                .bind(active)
                .bind(&search)
                .bind(&created_by)
                .bind(&wanted)
                .bind(key)
                .bind(&query.evaluation_runtime)
                .bind(&tags)
                .bind(stale)
        };
    }
    let count = bind!(sqlx::query_scalar(sqlx::AssertSqlSafe(count)));
    let count: i64 = count.fetch_one(&context.postgres).await?;
    let rows = bind!(sqlx::query(sqlx::AssertSqlSafe(rows)))
        .bind(page.limit)
        .bind(page.offset);
    let mut rows = rows.fetch(&context.postgres);
    let mut results = Vec::new();
    let (mut shown, mut turn) = (0, None);
    while let Some(row) = rows.try_next().await? {
        let filters = row.try_get::<Stored<&RawValue>, _>("filters")?;
        let weight = weight(filters.0.get());
        if turn.is_none() {
            turn = turns::show(shown + weight).await?;
        }
        let mut flag = Record::from_row(&row)?.show(true);
        if shown + weight > MOST_SHOWN {
            flag.filters = too_large();
        } else {
            shown += weight;
        }
        results.push(flag);
    }
    drop(rows);
    // The values are gone before the turn is.
    let answer = Json(page.answer(&context, &uri, count, results)).into_response();
    drop(turn);
    Ok(answer)
}

/// Creates a feature flag.
#[utoipa::path(post, path = "/api/projects/{team_id}/feature_flags",
    operation_id = "createFeatureFlag", tag = TAG, params(("team_id" = i64, Path)),
    request_body = FlagChange, responses((status = 201, body = FeatureFlag)))]
async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(change): Input<FlagChange>,
) -> Result<(StatusCode, Json<FeatureFlag>), ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let mut transaction = context.postgres.begin().await?;
    let team = &access.team;
    let flag = edit::create(&mut transaction, &context, team, access.user_id, change).await?;
    transaction.commit().await?;
    store().changed(team.id);
    Ok((StatusCode::CREATED, Json(flag.show(true))))
}

/// Returns a feature flag.
#[utoipa::path(get, path = "/api/projects/{team_id}/feature_flags/{id}",
    operation_id = "getFeatureFlag", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = FeatureFlag)))]
async fn get(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<Json<FeatureFlag>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let flag = Record::find(&context.postgres, access.team.id, id).await?;
    Ok(Json(flag.show(true)))
}

/// Changes a feature flag. `deleted` deletes and restores it.
#[utoipa::path(patch, path = "/api/projects/{team_id}/feature_flags/{id}",
    operation_id = "updateFeatureFlag", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    request_body = FlagChange, responses((status = 200, body = FeatureFlag)))]
async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(change): Input<FlagChange>,
) -> Result<Json<FeatureFlag>, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let mut transaction = context.postgres.begin().await?;
    let team = &access.team;
    let flag = edit::update(&mut transaction, &context, team, access.user_id, id, change).await?;
    transaction.commit().await?;
    store().changed(team.id);
    Ok(Json(flag.show(true)))
}

/// Not allowed, as in PostHog: a flag is deleted by changing `deleted`.
#[utoipa::path(delete, path = "/api/projects/{team_id}/feature_flags/{id}",
    operation_id = "deleteFeatureFlag", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), responses((status = 405)))]
async fn delete() -> (StatusCode, Json<Value>) {
    let detail = "Hard delete of this model is not allowed. Use a patch API call to set \
                  \"deleted\" to true";
    let body = json!({
        "type": "invalid_request", "code": "method_not_allowed", "detail": detail, "attr": null,
    });
    (StatusCode::METHOD_NOT_ALLOWED, Json(body))
}

/// What happened to a feature flag.
#[utoipa::path(get, path = "/api/projects/{team_id}/feature_flags/{id}/activity",
    operation_id = "getFeatureFlagActivity", tag = TAG,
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
    Record::find(&context.postgres, access.team.id, id).await?;
    Ok(Json(
        record::activity(&context, &access.team, Some(id), &query).await?,
    ))
}

/// What happened to all feature flags.
#[utoipa::path(get, path = "/api/projects/{team_id}/feature_flags/activity",
    operation_id = "listFeatureFlagActivity", tag = TAG,
    params(("team_id" = i64, Path), ActivityQuery),
    responses((status = 200, body = ActivityPage)))]
async fn all_activity(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ActivityQuery>,
    headers: HeaderMap,
) -> Result<Json<ActivityPage>, ApiError> {
    let scope = Scope::read("activity_log");
    let access = context.auth.team(&headers, TeamId(team), scope).await?;
    Ok(Json(
        record::activity(&context, &access.team, None, &query).await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CopyRequest {
    /// The projects to copy to, at most 50.
    target_project_ids: Vec<i64>,
    /// The copy is disabled, whatever the flag is.
    #[serde(default)]
    disable_copied_flag: bool,
    /// Copies the changes that are scheduled, too.
    #[serde(default)]
    copy_schedule: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Copied {
    id: i64,
    key: String,
    name: String,
    active: bool,
    team_id: i64,
    /// There was a flag with this key, and it is replaced.
    updated_existing: bool,
    /// Conditions on flags that the target does not have were left out, and the
    /// copy is disabled.
    flag_dependency_warnings: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct NotCopied {
    project_id: i64,
    error_message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CopyResult {
    success: Vec<Copied>,
    failed: Vec<NotCopied>,
}

/// Copies a feature flag to other projects. One with the same key is replaced.
#[utoipa::path(post, path = "/api/projects/{team_id}/feature_flags/{id}/copy",
    operation_id = "copyFeatureFlag", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    request_body = CopyRequest, responses((status = 200, body = CopyResult)))]
async fn copy(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(request): Input<CopyRequest>,
) -> Result<Json<CopyResult>, ApiError> {
    let source = access(&context, &headers, team, true).await?;
    if !(1..=MAX_TARGETS).contains(&request.target_project_ids.len()) {
        let detail = format!("Between 1 and {MAX_TARGETS} projects are needed.");
        return Err(ApiError::invalid("target_project_ids", detail));
    }
    let flag = Record::find(&context.postgres, source.team.id, id).await?;
    if flag.deleted {
        return Err(ApiError::NotFound);
    }
    let mut result = CopyResult {
        success: vec![],
        failed: vec![],
    };
    for &project_id in &request.target_project_ids {
        let copied = match access(&context, &headers, project_id, true).await {
            Ok(target) if target.team.id == source.team.id => Err(ApiError::invalid(
                "target_project_ids",
                "The flag is in this project.",
            )),
            Ok(target) => copy_to(&context, &source.team, &target, &flag, &request).await,
            Err(ApiError::NotFound | ApiError::Forbidden | ApiError::Refused(_)) => Err(
                ApiError::invalid("target_project_ids", "Project not found."),
            ),
            Err(error) => Err(error),
        };
        match copied {
            Ok(copied) => result.success.push(copied),
            Err(error @ (ApiError::Invalid { .. } | ApiError::Conflict(_))) => {
                let error_message = error.to_string();
                result.failed.push(NotCopied {
                    project_id,
                    error_message,
                });
            }
            Err(error) => return Err(error),
        }
    }
    Ok(Json(result))
}

/// Ids in one project by the ids in another, matched by name.
async fn matching_ids(
    context: &Context,
    statement: &'static str,
    source: i64,
    target: i64,
) -> Result<HashMap<i64, (String, Option<i64>)>, ApiError> {
    let rows = sqlx::query(statement).bind(source).bind(target);
    let rows = rows.fetch_all(&context.postgres).await?;
    let row =
        |row: &sqlx::postgres::PgRow| Ok((row.try_get(0)?, (row.try_get(1)?, row.try_get(2)?)));
    rows.iter()
        .map(row)
        .collect::<Result<_, sqlx::Error>>()
        .map_err(ApiError::from)
}

async fn copy_to(
    context: &Context,
    source: &Team,
    target: &TeamAccess,
    flag: &Record,
    request: &CopyRequest,
) -> Result<Copied, ApiError> {
    let (from, to) = (source.id.0, target.team.id.0);
    let flags = "SELECT s.id, s.key, t.id FROM feature_flags s LEFT JOIN feature_flags t \
                 ON t.team_id = $2 AND t.key = s.key AND t.deleted_at IS NULL AND t.active \
                 WHERE s.team_id = $1";
    let flags = matching_ids(context, flags, from, to).await?;
    let mut warnings = Vec::new();
    let mut filters = flag.filters.clone();
    if target.team.project_id != source.project_id {
        let (from, to) = (source.project_id.0, target.team.project_id.0);
        let cohorts = "SELECT s.id, s.name, min(t.id) FROM cohorts s LEFT JOIN cohorts t \
                       ON t.project_id = $2 AND t.name = s.name AND t.deleted_at IS NULL \
                       WHERE s.project_id = $1 GROUP BY s.id, s.name";
        let cohorts = matching_ids(context, cohorts, from, to).await?;
        let groups = "SELECT s.type_index::bigint, s.group_type, t.type_index::bigint \
                      FROM group_types s LEFT JOIN group_types t \
                      ON t.project_id = $2 AND t.group_type = s.group_type WHERE s.project_id = $1";
        let groups = matching_ids(context, groups, from, to).await?;
        rename(&mut filters, &cohorts, &groups)?;
    }
    let conditions = filters["groups"].as_array_mut().into_iter().flatten();
    for condition in conditions {
        let Some(Value::Array(properties)) = condition.get_mut("properties") else {
            continue;
        };
        properties.retain_mut(|property| {
            if property["type"] != "flag" {
                return true;
            }
            let id = property["key"].as_str().and_then(|key| key.parse().ok());
            match id.and_then(|id| flags.get(&id)) {
                Some((_, Some(target))) => {
                    property["key"] = target.to_string().into();
                    true
                }
                known => {
                    let key = known.map_or("unknown", |(key, _)| key.as_str());
                    warnings.push(format!(
                        "Dropped the dependency on '{key}': the project has no enabled flag with \
                         this key."
                    ));
                    false
                }
            }
        });
    }
    if flag.has_encrypted_payloads
        && let Some(Value::Object(payloads)) = filters.get_mut("payloads")
    {
        for payload in payloads.values_mut() {
            let sealed = payload.as_str().unwrap_or_default();
            let plain = context.secrets.open_text(PAYLOAD_PURPOSE, sealed);
            *payload = plain.map_err(ApiError::internal)?.into();
        }
    }
    // Nothing of a flag that is replaced may stay.
    let mut complete = serde_json::Map::new();
    for name in [
        "multivariate",
        "payloads",
        "holdout",
        "feature_enrollment",
        "early_exit",
    ] {
        complete.insert(name.into(), Value::Null);
    }
    complete.extend(filters.as_object().cloned().unwrap_or_default());
    let change = FlagChange {
        key: Some(flag.key.clone()),
        name: Some(flag.name.clone()),
        filters: Some(complete),
        active: Some(flag.active && !request.disable_copied_flag && warnings.is_empty()),
        ensure_experience_continuity: Some(flag.ensure_experience_continuity),
        evaluation_runtime: Some(flag.evaluation_runtime.clone()),
        bucketing_identifier: Some(flag.bucketing_identifier.clone()),
        is_remote_configuration: Some(flag.is_remote_configuration),
        has_encrypted_payloads: Some(flag.has_encrypted_payloads),
        ..FlagChange::default()
    };

    let team = &target.team;
    let mut transaction = context.postgres.begin().await?;
    let existing = "SELECT id FROM feature_flags \
                    WHERE team_id = $1 AND key = $2 AND deleted_at IS NULL";
    let existing = sqlx::query_scalar(existing).bind(team.id).bind(&flag.key);
    let existing: Option<i64> = existing.fetch_optional(&mut *transaction).await?;
    let user = target.user_id;
    let copy = match existing {
        Some(id) => edit::update(&mut transaction, context, team, user, id, change).await?,
        None => edit::create(&mut transaction, context, team, user, change).await?,
    };
    // Scheduled conditions name cohorts and flags of the source, so only what
    // means the same everywhere is copied.
    if request.copy_schedule {
        sqlx::query(
            "INSERT INTO scheduled_flag_changes (flag_id, change, run_at, created_by, \
             is_recurring, recurrence_interval, cron_expression, timezone, end_date) \
             SELECT $2, change, run_at, $3, \
             is_recurring, recurrence_interval, cron_expression, timezone, end_date \
             FROM scheduled_flag_changes \
             WHERE flag_id = $1 AND executed_at IS NULL \
             AND change ->> 'operation' IN ('update_status', 'update_variants')",
        )
        .bind(flag.id)
        .bind(copy.id)
        .bind(user)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    store().changed(team.id);
    Ok(Copied {
        id: copy.id,
        key: copy.key,
        name: copy.name,
        active: copy.active,
        team_id: copy.team_id,
        updated_existing: existing.is_some(),
        flag_dependency_warnings: warnings,
    })
}

type Names = HashMap<i64, (String, Option<i64>)>;

/// Cohorts and group types have other ids in another project.
fn rename(filters: &mut Value, cohorts: &Names, groups: &Names) -> Result<(), ApiError> {
    let group = |index: &mut Value| -> Result<(), ApiError> {
        let Some(id) = index.as_i64() else {
            return Ok(());
        };
        match groups.get(&id) {
            Some((_, Some(target))) => *index = (*target).into(),
            known => {
                let name = known.map_or("unknown", |(name, _)| name);
                let detail = format!("The project has no group type '{name}'.");
                return Err(ApiError::invalid("filters", detail));
            }
        }
        Ok(())
    };
    if let Some(index) = filters.get_mut("aggregation_group_type_index") {
        group(index)?;
    }
    for condition in filters["groups"].as_array_mut().into_iter().flatten() {
        if let Some(index) = condition.get_mut("aggregation_group_type_index") {
            group(index)?;
        }
        for property in condition["properties"].as_array_mut().into_iter().flatten() {
            if let Some(index) = property.get_mut("group_type_index") {
                group(index)?;
            }
            if property["type"] != "cohort" {
                continue;
            }
            let known = model::cohort_id(&property["value"]).and_then(|id| cohorts.get(&id));
            match known {
                Some((_, Some(target))) => property["value"] = (*target).into(),
                known => {
                    let name = known.map_or("unknown", |(name, _)| name);
                    let detail =
                        format!("The project has no cohort '{name}'. Create it there first.");
                    return Err(ApiError::invalid("filters", detail));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_ignores_separators() {
        let pattern = |text| search_pattern(text).unwrap();
        assert_eq!(
            pattern("MY_flag-key"),
            "MY[-_[:space:]]*flag[-_[:space:]]*key"
        );
        assert_eq!(pattern("_prod"), "[-_[:space:]]prod");
        assert_eq!(pattern("a.b(c"), "a\\.b\\(c");
        assert_eq!(pattern("--"), "\\-\\-");
        assert_eq!(search_pattern("  "), None);
    }

    #[test]
    fn lists_of_ids() {
        assert_eq!(ids(Some("1, 2"), "ids").unwrap(), Some(vec![1, 2]));
        assert_eq!(ids(Some("[1,\"2\"]"), "ids").unwrap(), Some(vec![1, 2]));
        assert_eq!(ids(None, "ids").unwrap(), None);
        assert!(ids(Some("x"), "ids").is_err());
    }
}
