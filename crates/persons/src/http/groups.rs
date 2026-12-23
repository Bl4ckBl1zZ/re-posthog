use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::ProjectId;
use app_core::persons::{MAX_ID_CHARS, Properties};
use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::persons::{Keys, PropertyDeletion};
use super::{MAX_PAGE_BYTES, begin_search, body, next, pattern, query, team, too_slow};
use crate::edit;
use crate::text::{clean, is_long};

const READ: Scope = Scope::read("group");
const WRITE: Scope = Scope::write("group");

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[schema(as = Group)]
pub(crate) struct GroupBody {
    pub group_type_index: i16,
    pub group_key: String,
    #[schema(value_type = HashMap<String, Value>)]
    pub group_properties: Properties,
    pub created_at: DateTime<Utc>,
}

type Row = (i16, String, sqlx::types::Json<Properties>, DateTime<Utc>);

impl From<Row> for GroupBody {
    fn from((group_type_index, group_key, properties, created_at): Row) -> Self {
        Self {
            group_type_index,
            group_key,
            group_properties: properties.0,
            created_at,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct GroupPage {
    /// Address of the next page. Null on the last one.
    pub next: Option<String>,
    /// Always null: pages only go forward.
    pub previous: Option<String>,
    pub results: Vec<GroupBody>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Filters {
    #[param(minimum = 0, maximum = 4)]
    group_type_index: i16,
    /// A part of the key or of the property `name`.
    search: Option<String>,
    /// A part of the key.
    group_key: Option<String>,
    /// 1 to 1,000; 100 if not given. Large groups can make a page shorter.
    limit: Option<i64>,
    /// From the address in `next`.
    cursor: Option<String>,
}

/// The groups of one type, by key.
#[utoipa::path(get, path = "/api/projects/{team_id}/groups", operation_id = "listGroups",
    params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = GroupPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 503, description = "The search took too long", body = ErrorBody)))]
pub(crate) async fn list(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
    filters: Result<Query<Filters>, QueryRejection>,
) -> Result<Json<GroupPage>, ApiError> {
    let team = team(&team_id)?;
    context.auth.team(&headers, team, READ).await?;
    let filters = query(filters)?;
    let limit = filters.limit.unwrap_or(100);
    if !(1..=1_000).contains(&limit) {
        return Err(ApiError::invalid("limit", "Must be between 1 and 1000."));
    }
    let given = |text: Option<String>| text.filter(|text| !text.is_empty()).map(|t| clean(&t));
    let (term, key) = (given(filters.search), given(filters.group_key));
    let begin = begin_search!("20s");
    let mut transaction = context.postgres.begin_with(begin).await?;
    type Found = (
        i16,
        String,
        sqlx::types::Json<Properties>,
        DateTime<Utc>,
        i64,
    );
    let mut rows: Vec<Found> = sqlx::query_as(
        "SELECT type_index, group_key, properties, created_at, found FROM (
             SELECT *, count(*) OVER () AS found, row_number() OVER (ORDER BY group_key) AS position,
                 sum(octet_length(properties::text)) OVER (ORDER BY group_key) AS total
             FROM (
         SELECT type_index, group_key, properties, created_at FROM groups
         WHERE team_id = $1 AND type_index = $2 AND ($3::text IS NULL OR group_key > $3)
             AND ($4::text IS NULL OR group_key ILIKE $4 OR properties->>'name' ILIKE $4)
             AND ($5::text IS NULL OR group_key ILIKE $5)
         ORDER BY group_key LIMIT $6
             ) AS found
         ) AS page
         WHERE total <= $7 OR position = 1 ORDER BY group_key",
    )
    .bind(team)
    .bind(filters.group_type_index)
    .bind(given(filters.cursor))
    .bind(term.as_deref().map(pattern))
    .bind(key.as_deref().map(pattern))
    .bind(limit + 1)
    .bind(MAX_PAGE_BYTES)
    .fetch_all(&mut *transaction)
    .await
    .map_err(too_slow)?;
    transaction.rollback().await?;
    rows.truncate(limit as usize);
    let has_more = rows.first().is_some_and(|row| row.4 > rows.len() as i64);
    let next = rows.last().filter(|_| has_more).map(|last| {
        let params = [
            (
                "group_type_index",
                Some(filters.group_type_index.to_string()),
            ),
            ("search", term),
            ("group_key", key),
            ("limit", Some(limit.to_string())),
            ("cursor", Some(last.1.clone())),
        ];
        next(&context, &format!("/api/projects/{team}/groups"), &params)
    });
    Ok(Json(GroupPage {
        next,
        previous: None,
        results: rows
            .into_iter()
            .map(|(index, key, properties, created_at, _)| {
                (index, key, properties, created_at).into()
            })
            .collect(),
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Which {
    #[param(minimum = 0, maximum = 4)]
    group_type_index: i16,
    group_key: String,
}

/// One group.
#[utoipa::path(get, path = "/api/projects/{team_id}/groups/find", operation_id = "getGroup",
    params(("team_id" = i64, Path), Which),
    responses((status = 200, body = GroupBody), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn find(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
    which: Result<Query<Which>, QueryRejection>,
) -> Result<Json<GroupBody>, ApiError> {
    let team = team(&team_id)?;
    context.auth.team(&headers, team, READ).await?;
    let which = query(which)?;
    let row: Row = sqlx::query_as(
        "SELECT type_index, group_key, properties, created_at FROM groups
         WHERE team_id = $1 AND type_index = $2 AND group_key = $3",
    )
    .bind(team)
    .bind(which.group_type_index)
    .bind(clean(&which.group_key))
    .fetch_one(&context.postgres)
    .await?;
    Ok(Json(row.into()))
}

#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub(crate) struct GroupType {
    /// As the SDK sends it.
    pub group_type: String,
    pub group_type_index: i16,
    pub name_singular: Option<String>,
    pub name_plural: Option<String>,
}

async fn all_types(context: &Context, project: ProjectId) -> Result<Vec<GroupType>, ApiError> {
    let types = sqlx::query_as(
        "SELECT group_type, type_index AS group_type_index, name_singular, name_plural
         FROM group_types WHERE project_id = $1 ORDER BY type_index",
    );
    Ok(types.bind(project).fetch_all(&context.postgres).await?)
}

/// All group types. The environments of a project share them.
#[utoipa::path(get, path = "/api/projects/{team_id}/groups_types",
    operation_id = "listGroupTypes", params(("team_id" = i64, Path)),
    responses((status = 200, body = Vec<GroupType>), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub(crate) async fn types(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
) -> Result<Json<Vec<GroupType>>, ApiError> {
    let access = context.auth.team(&headers, team(&team_id)?, READ).await?;
    Ok(Json(all_types(&context, access.team.project_id).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct GroupTypeNames {
    group_type_index: i16,
    /// Null removes the name. Left out, it stays.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    name_singular: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    name_plural: Option<Option<String>>,
}

/// Tells null from nothing.
#[expect(clippy::option_option, reason = "this is what they are for")]
fn present<'de, D>(from: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::deserialize(from).map(Some)
}

/// Changes how group types are called in the app. All or none.
#[utoipa::path(patch, path = "/api/projects/{team_id}/groups_types/update_metadata",
    operation_id = "renameGroupTypes", params(("team_id" = i64, Path)),
    request_body = Vec<GroupTypeNames>,
    responses((status = 200, body = Vec<GroupType>), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn rename_types(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
    names: Result<Json<Vec<GroupTypeNames>>, JsonRejection>,
) -> Result<Json<Vec<GroupType>>, ApiError> {
    let access = context.auth.team(&headers, team(&team_id)?, WRITE).await?;
    let project = access.team.project_id;
    let names = body(names)?;
    let mut transaction = context.postgres.begin().await?;
    for names in names {
        let singular = names.name_singular;
        let plural = names.name_plural;
        for (attr, name) in [("name_singular", &singular), ("name_plural", &plural)] {
            if name.iter().flatten().any(|name| is_long(name)) {
                let detail = format!("Must have at most {MAX_ID_CHARS} characters.");
                return Err(ApiError::invalid(attr, detail));
            }
        }
        let text = |name: &Option<Option<String>>| name.clone().flatten().map(|n| clean(&n));
        let changed = sqlx::query(
            "UPDATE group_types SET
                 name_singular = CASE WHEN $3 THEN $4 ELSE name_singular END,
                 name_plural = CASE WHEN $5 THEN $6 ELSE name_plural END
             WHERE project_id = $1 AND type_index = $2",
        )
        .bind(project)
        .bind(names.group_type_index)
        .bind(singular.is_some())
        .bind(text(&singular))
        .bind(plural.is_some())
        .bind(text(&plural))
        .execute(&mut *transaction)
        .await?;
        if changed.rows_affected() == 0 {
            return Err(ApiError::NotFound);
        }
    }
    transaction.commit().await?;
    Ok(Json(all_types(&context, project).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct GroupPropertyUpdate {
    key: String,
    /// Any JSON value.
    #[serde(default)]
    value: serde_json::Value,
}

async fn change(
    context: &Context,
    headers: &HeaderMap,
    team_id: &str,
    which: Result<Query<Which>, QueryRejection>,
    set: Properties,
    unset: Vec<String>,
) -> Result<Json<GroupBody>, ApiError> {
    let access = context.auth.team(headers, team(team_id)?, WRITE).await?;
    let which = query(which)?;
    let index = u8::try_from(which.group_type_index).map_err(|_| ApiError::NotFound)?;
    if set.keys().chain(&unset).any(String::is_empty) || set.len() + unset.len() == 0 {
        return Err(ApiError::invalid("key", "Must not be empty."));
    }
    edit::set_group(context, &access, index, &which.group_key, set, unset).await?;
    find(
        State(context.clone()),
        headers.clone(),
        Path(team_id.to_owned()),
        Ok(Query(which)),
    )
    .await
}

/// Sets a property of a group that exists.
#[utoipa::path(post, path = "/api/projects/{team_id}/groups/update_property",
    operation_id = "updateGroupProperty", params(("team_id" = i64, Path), Which),
    request_body = GroupPropertyUpdate,
    responses((status = 200, body = GroupBody), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 503, description = "Try again", body = ErrorBody)))]
pub(crate) async fn update_property(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
    which: Result<Query<Which>, QueryRejection>,
    update: Result<Json<GroupPropertyUpdate>, JsonRejection>,
) -> Result<Json<GroupBody>, ApiError> {
    context.auth.team(&headers, team(&team_id)?, WRITE).await?;
    let update = body(update)?;
    let set = Properties::from_iter([(update.key, update.value)]);
    change(&context, &headers, &team_id, which, set, vec![]).await
}

/// Removes properties of a group.
#[utoipa::path(post, path = "/api/projects/{team_id}/groups/delete_property",
    operation_id = "deleteGroupProperty", params(("team_id" = i64, Path), Which),
    request_body = PropertyDeletion,
    responses((status = 200, body = GroupBody), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 503, description = "Try again", body = ErrorBody)))]
pub(crate) async fn delete_property(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
    which: Result<Query<Which>, QueryRejection>,
    deletion: Result<Json<PropertyDeletion>, JsonRejection>,
) -> Result<Json<GroupBody>, ApiError> {
    context.auth.team(&headers, team(&team_id)?, WRITE).await?;
    let keys = match body(deletion)?.unset {
        Keys::One(key) => vec![key],
        Keys::Many(keys) => keys,
    };
    change(&context, &headers, &team_id, which, Properties::new(), keys).await
}
