use app_core::activity::{self, Entry};
use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::{Input, Page, PageQuery, Params, QueryOf, contains_pattern};
use app_core::ids::{ProjectId, TeamId};
use app_core::user_json;
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{clean_tags, names, present};

const TAG: &str = "definitions";
pub const READ: Scope = Scope::read("event_definition");
pub const WRITE: Scope = Scope::write("event_definition");

#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct EventDefinition {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    /// Someone checked that this event is right.
    pub verified: bool,
    /// Left out of the pickers.
    pub hidden: bool,
    /// When it was first seen.
    pub created_at: Option<DateTime<Utc>>,
    /// Rounded down to the hour.
    pub last_seen_at: Option<DateTime<Utc>>,
    /// Who to ask about it.
    #[schema(value_type = Option<Object>)]
    pub owner: Option<Value>,
    /// The property whose value says most about one of these events.
    pub primary_property: Option<String>,
    /// Queries that named it in the last 30 days, without those from the cache.
    pub query_usage_30_day: i64,
}

macro_rules! columns {
    () => {
        concat!(
            "id, name, description, tags, verified, hidden, first_seen_at AS created_at, ",
            "last_seen_at, primary_property, ",
            user_json!("event_definitions.owner"),
            " AS owner, (SELECT coalesce(sum(q.queries), 0)::bigint FROM event_queries q ",
            "WHERE q.event_definition_id = event_definitions.id AND q.day > current_date - 30) ",
            "AS query_usage_30_day"
        )
    };
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Filters {
    /// Words that are all in the name, in any order: `page view` finds `$pageview`.
    search: Option<String>,
    /// At most 1,000; 100 if not given.
    limit: Option<i64>,
    offset: Option<i64>,
    /// `event_custom` or `event_posthog`, whose names start with `$`.
    event_type: Option<String>,
    /// `name`, `last_seen_at` or `created_at`, with `-` for the reverse order. If not
    /// given, those of the last day come first.
    ordering: Option<String>,
    exclude_hidden: Option<bool>,
    verified: Option<bool>,
    /// Only events that were seen with this property.
    property: Option<String>,
    /// With one of these. A list as JSON, or with commas.
    tags: Option<String>,
}

/// The events that were ever seen.
#[utoipa::path(get, path = "/api/projects/{team_id}/event_definitions",
    operation_id = "listEventDefinitions", tag = TAG, params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = Page<EventDefinition>), (status = 400, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(filters): QueryOf<Filters>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<EventDefinition>>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    let page = PageQuery::new(filters.limit, filters.offset)?;
    let search = filters.search.as_deref().map(str::trim);
    let search = search.filter(|text| !text.is_empty());
    let of_type = match filters.event_type.as_deref() {
        None | Some("" | "event" | "all") => None,
        Some("event_custom") => Some(false),
        Some("event_posthog") => Some(true),
        Some(_) => return Err(ApiError::invalid("event_type", "There is no such type.")),
    };
    let order = match filters.ordering.as_deref() {
        // Seen lately stands for used often. A name that is exactly this comes first.
        None | Some("") => "lower(name) = lower($7) DESC, last_seen_at::date DESC NULLS LAST, name",
        Some("name") => "name",
        Some("-name") => "name DESC",
        Some("last_seen_at") => "last_seen_at NULLS FIRST, name",
        Some("-last_seen_at") => "last_seen_at DESC NULLS LAST, name",
        Some("created_at") => "first_seen_at NULLS FIRST, name",
        Some("-created_at") => "first_seen_at DESC NULLS LAST, name",
        Some(_) => return Err(ApiError::invalid("ordering", "Cannot be sorted by this.")),
    };
    let chosen = "project_id = $1 AND name ILIKE ALL($2) \
        AND ($3::boolean IS NULL OR starts_with(name, '$') = $3) \
        AND NOT (hidden AND $4) AND ($5::boolean IS NULL OR verified = $5) \
        AND ($6::text[] IS NULL OR tags && $6) AND $7::text IS NOT DISTINCT FROM $7 \
        AND ($8::text IS NULL OR name IN (SELECT event FROM event_properties \
            WHERE project_id = $1 AND property = $8))";
    let columns = columns!();
    let count = format!("SELECT count(*) FROM event_definitions WHERE {chosen}");
    let rows = format!(
        "SELECT {columns} FROM event_definitions WHERE {chosen} ORDER BY {order} \
         LIMIT $9 OFFSET $10"
    );
    let words = search.unwrap_or_default().split_whitespace().take(10);
    let patterns: Vec<_> = words.map(contains_pattern).collect();
    let tags = names(filters.tags.as_deref());
    macro_rules! bind {
        ($query:expr) => {
            $query
                .bind(access.team.project_id)
                .bind(&patterns)
                .bind(of_type)
                .bind(filters.exclude_hidden.unwrap_or(false))
                .bind(filters.verified)
                .bind(&tags)
                .bind(search)
                .bind(&filters.property)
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

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewEventDefinition {
    /// Exactly as it is sent. It cannot be changed later.
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    verified: bool,
    #[serde(default)]
    hidden: bool,
}

/// Describes an event before it is seen for the first time.
#[utoipa::path(post, path = "/api/projects/{team_id}/event_definitions",
    operation_id = "createEventDefinition", tag = TAG, params(("team_id" = i64, Path)),
    request_body = NewEventDefinition,
    responses((status = 201, body = EventDefinition), (status = 400, body = ErrorBody)))]
pub async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(new): Input<NewEventDefinition>,
) -> Result<(StatusCode, Json<EventDefinition>), ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let name = new.name.trim();
    // Ingestion does not store longer ones.
    if !(1..=200).contains(&name.chars().count()) || name.contains('\0') {
        return Err(ApiError::invalid("name", "Must have 1 to 200 characters."));
    }
    let mut transaction = context.postgres.begin().await?;
    let row: Option<EventDefinition> = sqlx::query_as(concat!(
        "INSERT INTO event_definitions (project_id, name, description, tags, verified, hidden) ",
        "VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (project_id, name) DO NOTHING RETURNING ",
        columns!()
    ))
    .bind(access.team.project_id)
    .bind(name)
    .bind(&new.description)
    .bind(clean_tags(new.tags)?)
    .bind(new.verified)
    .bind(new.hidden)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some(row) = row else {
        return Err(ApiError::Invalid {
            code: "unique",
            detail: "This project already has an event with this name.".into(),
            attr: Some("name".into()),
        });
    };
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope: "EventDefinition",
        item: &row.id.to_string(),
        action: "created",
        detail: json!({"name": row.name}),
    };
    activity::record(&mut transaction, entry).await?;
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(row)))
}

async fn one(
    db: impl sqlx::PgExecutor<'_>,
    project: ProjectId,
    id: Uuid,
) -> Result<EventDefinition, ApiError> {
    let row = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM event_definitions WHERE project_id = $1 AND id = $2"
    ));
    Ok(row.bind(project).bind(id).fetch_one(db).await?)
}

#[utoipa::path(get, path = "/api/projects/{team_id}/event_definitions/{id}",
    operation_id = "getEventDefinition", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = EventDefinition), (status = 404, body = ErrorBody)))]
pub async fn read(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<EventDefinition>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    Ok(Json(
        one(&context.postgres, access.team.project_id, id).await?,
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Named {
    name: String,
}

#[utoipa::path(get, path = "/api/projects/{team_id}/event_definitions/by_name",
    operation_id = "getEventDefinitionByName", tag = TAG,
    params(("team_id" = i64, Path), Named),
    responses((status = 200, body = EventDefinition), (status = 404, body = ErrorBody)))]
pub async fn by_name(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(named): QueryOf<Named>,
    headers: HeaderMap,
) -> Result<Json<EventDefinition>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    let row = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM event_definitions WHERE project_id = $1 AND name = $2"
    ));
    let row = row.bind(access.team.project_id).bind(named.name);
    Ok(Json(row.fetch_one(&context.postgres).await?))
}

/// What can be changed. Whatever is left out stays.
#[derive(Debug, Deserialize, ToSchema)]
pub struct EventDefinitionChange {
    pub description: Option<String>,
    pub tags: Option<Vec<String>>,
    pub verified: Option<bool>,
    pub hidden: Option<bool>,
    /// The id of a member of the organization, or null for nobody.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<i64>)]
    pub owner: Option<Option<i64>>,
    /// The name of a property, or null for none.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    pub primary_property: Option<Option<String>>,
}

#[utoipa::path(patch, path = "/api/projects/{team_id}/event_definitions/{id}",
    operation_id = "updateEventDefinition", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    request_body = EventDefinitionChange,
    responses((status = 200, body = EventDefinition), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
    Input(change): Input<EventDefinitionChange>,
) -> Result<Json<EventDefinition>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let property = change.primary_property.map(|name| {
        let name = name.map(|name| name.trim().to_owned());
        name.filter(|name| !name.is_empty())
    });
    if let Some(Some(name)) = &property
        && (name.chars().count() > 200 || name.contains('\0'))
    {
        let detail = "Must have at most 200 characters.";
        return Err(ApiError::invalid("primary_property", detail));
    }
    let mut transaction = context.postgres.begin().await?;
    if let Some(Some(owner)) = change.owner {
        let is_member: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM organization_members
             WHERE organization_id = $1 AND user_id = $2)",
        )
        .bind(access.team.organization_id)
        .bind(owner)
        .fetch_one(&mut *transaction)
        .await?;
        if !is_member {
            let detail = "There is no such member in this organization.";
            return Err(ApiError::invalid("owner", detail));
        }
    }
    let row: EventDefinition = sqlx::query_as(concat!(
        "UPDATE event_definitions SET description = coalesce($3, description), ",
        "tags = coalesce($4, tags), verified = coalesce($5, verified), ",
        "hidden = coalesce($6, hidden), ",
        "owner = CASE WHEN $7 THEN $8 ELSE owner END, ",
        "primary_property = CASE WHEN $9 THEN $10 ELSE primary_property END ",
        "WHERE project_id = $1 AND id = $2 RETURNING ",
        columns!()
    ))
    .bind(access.team.project_id)
    .bind(id)
    .bind(&change.description)
    .bind(change.tags.map(clean_tags).transpose()?)
    .bind(change.verified)
    .bind(change.hidden)
    .bind(change.owner.is_some())
    .bind(change.owner.flatten())
    .bind(property.is_some())
    .bind(property.flatten())
    .fetch_one(&mut *transaction)
    .await?;
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope: "EventDefinition",
        item: &id.to_string(),
        action: "changed",
        detail: json!({"name": row.name}),
    };
    activity::record(&mut transaction, entry).await?;
    transaction.commit().await?;
    Ok(Json(row))
}

/// Forgets the event until it is seen again. Its data stays.
#[utoipa::path(delete, path = "/api/projects/{team_id}/event_definitions/{id}",
    operation_id = "deleteEventDefinition", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
pub async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), WRITE).await?;
    let mut transaction = context.postgres.begin().await?;
    let name: String = sqlx::query_scalar(
        "DELETE FROM event_definitions WHERE project_id = $1 AND id = $2 RETURNING name",
    )
    .bind(access.team.project_id)
    .bind(id)
    .fetch_one(&mut *transaction)
    .await?;
    sqlx::query("DELETE FROM event_properties WHERE project_id = $1 AND event = $2")
        .bind(access.team.project_id)
        .bind(&name)
        .execute(&mut *transaction)
        .await?;
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope: "EventDefinition",
        item: &id.to_string(),
        action: "deleted",
        detail: json!({"name": name}),
    };
    activity::record(&mut transaction, entry).await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
