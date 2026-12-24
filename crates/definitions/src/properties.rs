use app_core::activity::{self, Entry};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::{Input, Page, PageQuery, Params, QueryOf, contains_pattern};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::events::{READ, WRITE};
use crate::{clean_tags, names, present};

const TAG: &str = "definitions";

/// Calculated from the events of a session, so they are always there.
const SESSION: [(&str, &str); 23] = [
    ("$autocapture_count", "Numeric"),
    ("$end_current_url", "String"),
    ("$end_hostname", "String"),
    ("$end_pathname", "String"),
    ("$end_timestamp", "DateTime"),
    ("$entry_current_url", "String"),
    ("$entry_fbclid", "String"),
    ("$entry_gad_source", "String"),
    ("$entry_gclid", "String"),
    ("$entry_hostname", "String"),
    ("$entry_pathname", "String"),
    ("$entry_referring_domain", "String"),
    ("$entry_utm_campaign", "String"),
    ("$entry_utm_content", "String"),
    ("$entry_utm_medium", "String"),
    ("$entry_utm_source", "String"),
    ("$entry_utm_term", "String"),
    ("$is_bounce", "Boolean"),
    ("$pageview_count", "Numeric"),
    ("$screen_count", "Numeric"),
    ("$session_duration", "Numeric"),
    ("$start_timestamp", "DateTime"),
    ("session_id", "String"),
];

#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct PropertyDefinition {
    /// A uuid. Properties of sessions have their name here.
    pub id: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub verified: bool,
    /// Left out of the pickers.
    pub hidden: bool,
    /// `String`, `Numeric`, `Boolean`, `DateTime` or `Duration`. Null if it is not known.
    pub property_type: Option<String>,
    pub is_numerical: bool,
    /// Whether one of the events in `event_names` was seen with it. Null without them.
    pub is_seen_on_filtered_events: Option<bool>,
}

macro_rules! columns {
    () => {
        "id::text, name, description, tags, verified, hidden, property_type, \
         coalesce(property_type = 'Numeric', false) AS is_numerical"
    };
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Filters {
    /// `event`, `person`, `group` or `session`; `event` if not given.
    r#type: Option<String>,
    /// Needed for `group`.
    #[param(minimum = 0, maximum = 4)]
    group_type_index: Option<i16>,
    /// In the name. Several words can be in any order.
    search: Option<String>,
    /// At most 1,000; 100 if not given.
    limit: Option<i64>,
    offset: Option<i64>,
    /// Properties of these events come first. A list as JSON, or with commas.
    event_names: Option<String>,
    /// Leaves out properties that those events never had.
    filter_by_event_names: Option<bool>,
    /// Only these. A list as JSON, or with commas.
    properties: Option<String>,
    /// All but these. A list as JSON, or with commas.
    excluded_properties: Option<String>,
    is_numerical: Option<bool>,
    /// Only, or none, of those that start with `$feature/`.
    is_feature_flag: Option<bool>,
    exclude_hidden: Option<bool>,
    /// Leaves out those of the SDKs, whose names start with `$`.
    exclude_core_properties: Option<bool>,
    verified: Option<bool>,
    /// With one of these. A list as JSON, or with commas.
    tags: Option<String>,
    /// `name` or `-name`. If not given, those of the events and verified ones come first.
    ordering: Option<String>,
}

/// The properties that were ever seen.
#[utoipa::path(get, path = "/api/projects/{team_id}/property_definitions",
    operation_id = "listPropertyDefinitions", tag = TAG,
    params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = Page<PropertyDefinition>),
        (status = 400, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(filters): QueryOf<Filters>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<PropertyDefinition>>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    let page = PageQuery::new(filters.limit, filters.offset)?;
    let words: Vec<String> = filters
        .search
        .iter()
        .flat_map(|search| search.split_whitespace())
        .take(10)
        .map(str::to_owned)
        .collect();
    let kind: i16 = match filters.r#type.as_deref() {
        None | Some("" | "event") => 1,
        Some("person") => 2,
        Some("group") => 3,
        Some("session") => {
            let rows = sessions(&words, &filters);
            let count = rows.len() as i64;
            let (skip, take) = (page.offset as usize, page.limit as usize);
            let rows = rows.into_iter().skip(skip).take(take).collect();
            return Ok(Json(page.answer(&context, &uri, count, rows)));
        }
        Some(_) => return Err(ApiError::invalid("type", "There is no such type.")),
    };
    if kind == 3 && filters.group_type_index.is_none() {
        let detail = "This field is required for groups.";
        return Err(ApiError::invalid("group_type_index", detail));
    }
    let of_events = "EXISTS (SELECT FROM event_properties e WHERE e.project_id = $1 \
        AND e.property = name AND e.event = ANY($8))";
    let chosen = format!(
        "project_id = $1 AND type = $2 AND ($2 <> 3 OR group_type_index = $3) \
         AND name ILIKE ALL($4) AND ($5::text[] IS NULL OR name = ANY($5)) \
         AND ($6::text[] IS NULL OR name <> ALL($6)) \
         AND ($7::boolean IS NULL OR starts_with(name, '$feature/') = $7) \
         AND (NOT $9 OR {of_events}) \
         AND ($10::boolean IS NULL OR coalesce(property_type = 'Numeric', false) = $10) \
         AND NOT (hidden AND $11) AND $12::text IS NOT DISTINCT FROM $12 \
         AND ($13::boolean IS NULL OR verified = $13) AND ($14::text[] IS NULL OR tags && $14) \
         AND NOT (starts_with(name, '$') AND $15)"
    );
    let order = match filters.ordering.as_deref() {
        None | Some("") => {
            "lower(name) = lower($12) DESC, is_seen_on_filtered_events DESC NULLS LAST, \
             verified DESC, name"
        }
        Some("name") => "name",
        Some("-name") => "name DESC",
        Some(_) => return Err(ApiError::invalid("ordering", "Cannot be sorted by this.")),
    };
    let columns = columns!();
    let count = format!("SELECT count(*) FROM property_definitions WHERE {chosen}");
    let rows = format!(
        "SELECT {columns}, CASE WHEN $8::text[] IS NOT NULL THEN {of_events} END \
             AS is_seen_on_filtered_events \
         FROM property_definitions WHERE {chosen} \
         ORDER BY {order} LIMIT $16 OFFSET $17"
    );
    let patterns: Vec<_> = words.iter().map(|word| contains_pattern(word)).collect();
    let events = names(filters.event_names.as_deref()).filter(|names| !names.is_empty());
    let only = names(filters.properties.as_deref());
    let without = names(filters.excluded_properties.as_deref());
    let search = filters.search.as_deref().map(str::trim);
    let tags = names(filters.tags.as_deref());
    macro_rules! bind {
        ($query:expr) => {
            $query
                .bind(access.team.project_id)
                .bind(kind)
                .bind(filters.group_type_index)
                .bind(&patterns)
                .bind(&only)
                .bind(&without)
                .bind(filters.is_feature_flag)
                .bind(&events)
                .bind(filters.filter_by_event_names.unwrap_or(false) && events.is_some())
                .bind(filters.is_numerical)
                .bind(filters.exclude_hidden.unwrap_or(false))
                .bind(search.unwrap_or_default())
                .bind(filters.verified)
                .bind(&tags)
                .bind(filters.exclude_core_properties.unwrap_or(false))
        };
    }
    let count = bind!(sqlx::query_scalar(sqlx::AssertSqlSafe(count)));
    let rows = bind!(sqlx::query_as(sqlx::AssertSqlSafe(rows)))
        .bind(page.limit)
        .bind(page.offset);
    let (count, rows) = tokio::try_join!(
        count.fetch_one(&context.postgres),
        rows.fetch_all(&context.postgres)
    )?;
    Ok(Json(page.answer(&context, &uri, count, rows)))
}

fn sessions(words: &[String], filters: &Filters) -> Vec<PropertyDefinition> {
    let words: Vec<_> = words.iter().map(|word| word.to_lowercase()).collect();
    let only = names(filters.properties.as_deref());
    let without = names(filters.excluded_properties.as_deref()).unwrap_or_default();
    let found = SESSION.iter().filter(|(name, kind)| {
        let is_number = *kind == "Numeric";
        words.iter().all(|word| name.contains(word.as_str()))
            && only
                .as_ref()
                .is_none_or(|only| only.iter().any(|n| n == name))
            && !without.iter().any(|n| n == name)
            && filters
                .is_numerical
                .is_none_or(|wanted| wanted == is_number)
            && filters.is_feature_flag != Some(true)
            // They have no tags, and nobody can say that they are right.
            && filters.verified != Some(true)
            && names(filters.tags.as_deref()).is_none()
    });
    let rows = found.map(|(name, kind)| PropertyDefinition {
        id: (*name).to_owned(),
        name: (*name).to_owned(),
        description: String::new(),
        tags: vec![],
        verified: false,
        hidden: false,
        property_type: Some((*kind).to_owned()),
        is_numerical: *kind == "Numeric",
        is_seen_on_filtered_events: None,
    });
    rows.collect()
}

#[utoipa::path(get, path = "/api/projects/{team_id}/property_definitions/{id}",
    operation_id = "getPropertyDefinition", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = PropertyDefinition), (status = 404, body = ErrorBody)))]
pub async fn read(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<PropertyDefinition>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    let row = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        ", NULL::boolean AS is_seen_on_filtered_events ",
        "FROM property_definitions WHERE project_id = $1 AND id = $2"
    ));
    let row = row.bind(access.team.project_id).bind(id);
    Ok(Json(row.fetch_one(&context.postgres).await?))
}

/// What can be changed. Whatever is left out stays.
#[derive(Debug, Deserialize, ToSchema)]
pub struct PropertyDefinitionChange {
    description: Option<String>,
    tags: Option<Vec<String>>,
    verified: Option<bool>,
    hidden: Option<bool>,
    /// How filters and queries read the values. Null: as text.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    property_type: Option<Option<String>>,
}

#[utoipa::path(patch, path = "/api/projects/{team_id}/property_definitions/{id}",
    operation_id = "updatePropertyDefinition", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    request_body = PropertyDefinitionChange,
    responses((status = 200, body = PropertyDefinition), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
    Input(change): Input<PropertyDefinitionChange>,
) -> Result<Json<PropertyDefinition>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let known = ["String", "Numeric", "Boolean", "DateTime", "Duration"];
    let kind = change.property_type;
    if let Some(Some(kind)) = &kind
        && !known.contains(&kind.as_str())
    {
        let detail = "Must be String, Numeric, Boolean, DateTime or Duration.";
        return Err(ApiError::invalid("property_type", detail));
    }
    let mut transaction = context.postgres.begin().await?;
    let row: PropertyDefinition = sqlx::query_as(concat!(
        "UPDATE property_definitions SET description = coalesce($3, description), ",
        "tags = coalesce($4, tags), verified = coalesce($5, verified), ",
        "hidden = coalesce($6, hidden), ",
        "property_type = CASE WHEN $7 THEN $8 ELSE property_type END ",
        "WHERE project_id = $1 AND id = $2 RETURNING ",
        columns!(),
        ", NULL::boolean AS is_seen_on_filtered_events"
    ))
    .bind(access.team.project_id)
    .bind(id)
    .bind(&change.description)
    .bind(change.tags.map(clean_tags).transpose()?)
    .bind(change.verified)
    .bind(change.hidden)
    .bind(kind.is_some())
    .bind(kind.flatten())
    .fetch_one(&mut *transaction)
    .await?;
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope: "PropertyDefinition",
        item: &row.id,
        action: "changed",
        detail: json!({"name": row.name}),
    };
    activity::record(&mut transaction, entry).await?;
    transaction.commit().await?;
    Ok(Json(row))
}

/// Forgets the property until it is seen again. Its data stays.
#[utoipa::path(delete, path = "/api/projects/{team_id}/property_definitions/{id}",
    operation_id = "deletePropertyDefinition", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
pub async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let project = access.team.project_id;
    let mut transaction = context.postgres.begin().await?;
    let (name, kind): (String, i16) = sqlx::query_as(
        "DELETE FROM property_definitions WHERE project_id = $1 AND id = $2 RETURNING name, type",
    )
    .bind(project)
    .bind(id)
    .fetch_one(&mut *transaction)
    .await?;
    if kind == 1 {
        sqlx::query("DELETE FROM event_properties WHERE project_id = $1 AND property = $2")
            .bind(project)
            .bind(&name)
            .execute(&mut *transaction)
            .await?;
    }
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope: "PropertyDefinition",
        item: &id.to_string(),
        action: "deleted",
        detail: json!({"name": name}),
    };
    activity::record(&mut transaction, entry).await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
