//! Who changed what. Entries hold ids, names of things, and what was changed from what to what,
//! see `app_core::activity::change`. Never tokens, passwords or addresses of people.

use app_core::activity::{Entry, record};
use app_core::auth::{Level, Scope};
use app_core::csv;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::UserId;
use app_query::dates::Clock;
use axum::Json;
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse as _, Response};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::http::{Ids, Params, Service};
use super::organizations::UserBasic;

/// A change to an organisation, not to one of its environments.
pub async fn record_in_organization(
    db: &mut PgConnection,
    organization: Uuid,
    user: i64,
    scope: &str,
    item: impl ToString,
    action: &str,
    detail: Value,
) -> Result<(), sqlx::Error> {
    let entry = Entry {
        organization,
        team: None,
        user: Some(UserId(user)),
        scope,
        item: &item.to_string(),
        action,
        detail,
    };
    record(db, entry).await
}

/// For changes to an account or a personal key: an entry in each organisation of the
/// user that is one of `among`.
pub async fn record_for_user(
    db: &mut PgConnection,
    user: i64,
    scope: &str,
    item: &str,
    action: &str,
    detail: Value,
    among: &[Uuid],
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO activity_log (organization_id, user_id, scope, item_id, action, detail)
         SELECT organization_id, $1, $2, $3, $4, $5 FROM organization_members
         WHERE user_id = $1 AND organization_id = ANY($6)",
    )
    .bind(user)
    .bind(scope)
    .bind(item)
    .bind(action)
    .bind(detail)
    .bind(among)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Activity {
    id: i64,
    /// Null for the server itself, and if the user no longer belongs to the organisation.
    #[sqlx(json(nullable))]
    user: Option<UserBasic>,
    /// The server did it by itself, for example a scheduled change.
    is_system: bool,
    organization_id: Uuid,
    /// The environment.
    team_id: Option<i64>,
    /// Kind of object, such as `Project`.
    scope: String,
    item_id: String,
    #[sqlx(rename = "action")]
    activity: String,
    /// `name` of the thing, and `changes`: names of fields, or `{field, before, after}`.
    #[schema(value_type = Object)]
    detail: Value,
    created_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct ActivityList {
    /// Newest first. Pass the last `id` as `before` for the next ones.
    results: Vec<Activity>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ActivityFilter {
    /// Kinds of things, separated by commas, such as `FeatureFlag,Insight`.
    scope: Option<String>,
    item_id: Option<String>,
    /// Several, separated by commas.
    item_ids: Option<String>,
    /// Uuids of members, separated by commas.
    user: Option<String>,
    /// Only what the server did by itself, or only what people did.
    is_system: Option<bool>,
    /// What was done, separated by commas, such as `created,updated`.
    activity: Option<String>,
    /// Name of a field that was changed.
    field: Option<String>,
    /// Text in names, fields and values.
    search: Option<String>,
    /// Such as `2026-12-24` or `-7d`.
    date_from: Option<String>,
    date_to: Option<String>,
    /// For the two dates. Default UTC.
    timezone: Option<String>,
    /// Environments, separated by commas.
    teams: Option<String>,
    /// Only entries older than the one with this id.
    before: Option<i64>,
    /// Default 100, at most 500.
    limit: Option<i64>,
}

/// `None` without the filter. Empty parts do not count.
fn listed(text: Option<&str>) -> Option<Vec<String>> {
    let parts = text?.split(',').map(str::trim);
    let parts: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.into_iter().map(str::to_owned).collect())
}

/// As `listed`, for numbers and uuids.
fn listed_as<T: std::str::FromStr>(
    attr: &str,
    text: Option<&str>,
) -> Result<Option<Vec<T>>, ApiError> {
    let read = |part: String| part.parse().ok();
    let all = |parts: Vec<String>| parts.into_iter().map(read).collect::<Option<Vec<T>>>();
    match listed(text).map(all) {
        Some(None) => Err(ApiError::invalid(attr, "This is not a list of ids.")),
        Some(ids) => Ok(ids),
        None => Ok(None),
    }
}

async fn entries(
    pool: &sqlx::PgPool,
    organization: Uuid,
    reachable: Option<Vec<i64>>,
    filter: &ActivityFilter,
    limit: i64,
) -> Result<Vec<Activity>, ApiError> {
    let timezone = filter.timezone.as_deref().unwrap_or("UTC");
    let timezone = timezone.parse::<chrono_tz::Tz>();
    let clock = Clock {
        now: Utc::now(),
        timezone: timezone
            .map_err(|_| ApiError::invalid("timezone", "This is not a known time zone."))?,
        week_starts_monday: true,
    };
    let given = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
    let (from, to) = (given(&filter.date_from), given(&filter.date_to));
    let range = clock.range(from.as_deref(), to.as_deref(), false);
    let range =
        range.map_err(|text| ApiError::invalid("date_from", format!("`{text}` is not a date.")))?;
    let users = listed_as::<Uuid>("user", filter.user.as_deref())?;
    let teams = listed_as::<i64>("teams", filter.teams.as_deref())?;
    let search = given(&filter.search).map(|text| {
        let text = text.replace('\\', "\\\\").replace('%', "\\%");
        format!("%{}%", text.replace('_', "\\_"))
    });
    let entries = sqlx::query_as(
        "SELECT a.id, a.organization_id, a.team_id, a.scope, a.user_id IS NULL AS is_system,
                a.item_id, a.action, a.detail, a.created_at,
                CASE WHEN u.id IS NOT NULL THEN jsonb_build_object(
                    'uuid', u.uuid, 'name', u.name, 'email', u.email,
                    'picture', u.picture) END AS \"user\"
         FROM activity_log a
         LEFT JOIN organization_members m
             ON m.organization_id = a.organization_id AND m.user_id = a.user_id
         LEFT JOIN users u ON u.id = m.user_id
         WHERE a.organization_id = $1
             AND ($2::bigint[] IS NULL OR a.team_id = ANY($2))
             AND ($3::text[] IS NULL OR a.scope = ANY($3))
             AND ($4::text IS NULL OR a.item_id = $4)
             AND ($5::bigint IS NULL OR a.id < $5)
             AND ($7::text[] IS NULL OR a.item_id = ANY($7))
             AND ($8::uuid[] IS NULL OR u.uuid = ANY($8))
             AND ($9::boolean IS NULL OR (a.user_id IS NULL) = $9)
             AND ($10::text[] IS NULL OR a.action = ANY($10))
             AND ($11::text IS NULL
                 OR a.detail @> jsonb_build_object('changes', jsonb_build_array($11::text))
                 OR a.detail @> jsonb_build_object('fields', jsonb_build_array($11::text))
                 OR a.detail @> jsonb_build_object('changes',
                     jsonb_build_array(jsonb_build_object('field', $11::text))))
             AND ($12::text IS NULL OR a.item_id ILIKE $12 OR a.detail::text ILIKE $12)
             AND ($13::timestamptz IS NULL OR a.created_at >= $13)
             AND ($14::timestamptz IS NULL OR a.created_at <= $14)
             AND ($15::bigint[] IS NULL OR a.team_id = ANY($15))
         ORDER BY a.id DESC LIMIT $6",
    )
    .bind(organization)
    .bind(reachable)
    .bind(listed(filter.scope.as_deref()))
    .bind(&filter.item_id)
    .bind(filter.before)
    .bind(limit)
    .bind(listed(filter.item_ids.as_deref()))
    .bind(users)
    .bind(filter.is_system)
    .bind(listed(filter.activity.as_deref()))
    .bind(given(&filter.field))
    .bind(search)
    .bind(range.from)
    .bind(range.to)
    .bind(teams)
    .fetch_all(pool)
    .await?;
    Ok(entries)
}

async fn list(
    pool: &sqlx::PgPool,
    organization: Uuid,
    teams: Option<Vec<i64>>,
    filter: ActivityFilter,
) -> Result<Json<ActivityList>, ApiError> {
    let limit = filter.limit.unwrap_or(100).clamp(1, 500);
    let results = entries(pool, organization, teams, &filter, limit).await?;
    Ok(Json(ActivityList { results }))
}

/// Rows of a file. More would take much memory at once.
const MAX_EXPORT: i64 = 10_000;

async fn export(
    pool: &sqlx::PgPool,
    organization: Uuid,
    teams: Option<Vec<i64>>,
    filter: ActivityFilter,
) -> Result<Response, ApiError> {
    let entries = entries(pool, organization, teams, &filter, MAX_EXPORT).await?;
    let mut file = String::new();
    let titles = [
        "Time", "User", "E-mail", "Activity", "Kind", "Item", "Name", "Details",
    ];
    csv::push_line(&mut file, titles);
    for entry in entries {
        let time = entry.created_at.to_rfc3339_opts(SecondsFormat::Secs, true);
        let name = entry.detail["name"].as_str().unwrap_or_default().to_owned();
        let (user, email) = match entry.user {
            Some(user) => (user.name, user.email),
            None if entry.is_system => ("System".into(), String::new()),
            None => Default::default(),
        };
        let detail = entry.detail.to_string();
        let cells = [
            time.as_str(),
            &user,
            &email,
            &entry.activity,
            &entry.scope,
            &entry.item_id,
            &name,
            &detail,
        ];
        csv::push_line(&mut file, cells);
    }
    let headers = [
        (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
        (
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"activity.csv\"",
        ),
    ];
    Ok((headers, file).into_response())
}

/// What happened in the organisation. For admins, since it names private projects.
#[utoipa::path(get, path = "/api/organizations/{organization}/activity_log/",
    operation_id = "listOrganizationActivity", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`"), ActivityFilter),
    responses((status = 200, body = ActivityList), (status = "4XX", body = ErrorBody)))]
pub async fn organization_activity(
    Service(accounts): Service,
    headers: HeaderMap,
    Ids(organization): Ids<String>,
    Params(filter): Params<ActivityFilter>,
) -> Result<Json<ActivityList>, ApiError> {
    let scope = Scope::read("activity_log");
    let access = accounts
        .organization(&headers, &organization, scope, Level::Admin)
        .await?;
    list(&accounts.pool, access.id, None, filter).await
}

/// The same as a file, without `limit`: the newest 10,000.
#[utoipa::path(get, path = "/api/organizations/{organization}/activity_log/export/",
    operation_id = "exportOrganizationActivity", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`"), ActivityFilter),
    responses((status = 200, body = String, content_type = "text/csv"),
        (status = "4XX", body = ErrorBody)))]
pub async fn export_organization_activity(
    Service(accounts): Service,
    headers: HeaderMap,
    Ids(organization): Ids<String>,
    Params(filter): Params<ActivityFilter>,
) -> Result<Response, ApiError> {
    let scope = Scope::read("activity_log");
    let access = accounts
        .organization(&headers, &organization, scope, Level::Admin)
        .await?;
    export(&accounts.pool, access.id, None, filter).await
}

/// What happened in the environments of the project. For all who can open it.
#[utoipa::path(get, path = "/api/projects/{project}/activity_log/",
    operation_id = "listProjectActivity", tag = "projects",
    params(("project" = String, Path, description = "Id, or `@current`"), ActivityFilter),
    responses((status = 200, body = ActivityList), (status = "4XX", body = ErrorBody)))]
pub async fn project_activity(
    Service(accounts): Service,
    headers: HeaderMap,
    Ids(project): Ids<String>,
    Params(filter): Params<ActivityFilter>,
) -> Result<Json<ActivityList>, ApiError> {
    let scope = Scope::read("activity_log");
    let access = accounts
        .project_access(&headers, &project, scope, Level::Member)
        .await?;
    let teams = access.reachable_teams();
    list(&accounts.pool, access.organization_id, Some(teams), filter).await
}

/// The same as a file, without `limit`: the newest 10,000.
#[utoipa::path(get, path = "/api/projects/{project}/activity_log/export/",
    operation_id = "exportProjectActivity", tag = "projects",
    params(("project" = String, Path, description = "Id, or `@current`"), ActivityFilter),
    responses((status = 200, body = String, content_type = "text/csv"),
        (status = "4XX", body = ErrorBody)))]
pub async fn export_project_activity(
    Service(accounts): Service,
    headers: HeaderMap,
    Ids(project): Ids<String>,
    Params(filter): Params<ActivityFilter>,
) -> Result<Response, ApiError> {
    let scope = Scope::read("activity_log");
    let access = accounts
        .project_access(&headers, &project, scope, Level::Member)
        .await?;
    let teams = access.reachable_teams();
    export(&accounts.pool, access.organization_id, Some(teams), filter).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_in_the_address() {
        assert_eq!(listed(None), None);
        assert_eq!(listed(Some(" , ")), None);
        assert_eq!(listed(Some("a, b,")).unwrap(), ["a", "b"]);
        assert_eq!(
            listed_as::<i64>("x", Some("1,2")).unwrap(),
            Some(vec![1, 2])
        );
        assert!(listed_as::<i64>("x", Some("1,b")).is_err());
        assert_eq!(listed_as::<i64>("x", None).unwrap(), None);
    }
}
