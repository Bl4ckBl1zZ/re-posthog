//! Changes of many definitions at once, and the tags they have.

use app_core::activity::{self, Entry};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::{Input, Params};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::clean_tags;
use crate::events::{READ, WRITE};

const TAG: &str = "definitions";
/// Each has its own entry in the activity log.
const MOST: usize = 500;

#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum TagsAction {
    /// To those that are there.
    Add,
    Remove,
    /// Instead of those that are there.
    Set,
}

impl TagsAction {
    fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Remove => "remove",
            Self::Set => "set",
        }
    }
}

/// Whatever is left out stays.
#[derive(Debug, Deserialize, ToSchema)]
#[schema(as = DefinitionsChange)]
pub struct BulkChange {
    /// At most 500.
    ids: Vec<Uuid>,
    /// What to do with `tags`.
    tags_action: Option<TagsAction>,
    #[serde(default)]
    tags: Vec<String>,
    verified: Option<bool>,
    hidden: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BulkChanged {
    /// How many there were. Ids that do not exist are left out.
    updated: usize,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Tags {
    results: Vec<String>,
}

struct Kind {
    table: &'static str,
    scope: &'static str,
}

const EVENTS: Kind = Kind {
    table: "event_definitions",
    scope: "EventDefinition",
};
const PROPERTIES: Kind = Kind {
    table: "property_definitions",
    scope: "PropertyDefinition",
};

async fn change(
    context: &Context,
    team: i64,
    headers: &HeaderMap,
    kind: &Kind,
    change: BulkChange,
) -> Result<Json<BulkChanged>, ApiError> {
    let access = context.auth.team(headers, TeamId(team), WRITE).await?;
    if !(1..=MOST).contains(&change.ids.len()) {
        return Err(ApiError::invalid("ids", "Send 1 to 500 ids at once."));
    }
    let tags = clean_tags(change.tags)?;
    let sql = format!(
        "UPDATE {} SET tags = CASE $3::text
             WHEN 'add' THEN ARRAY(
                 SELECT DISTINCT tag FROM unnest(tags || $4::text[]) AS tag ORDER BY tag)
             WHEN 'remove' THEN ARRAY(
                 SELECT tag FROM unnest(tags) AS tag WHERE tag <> ALL($4::text[]) ORDER BY tag)
             WHEN 'set' THEN $4::text[]
             ELSE tags END,
             verified = coalesce($5, verified), hidden = coalesce($6, hidden)
         WHERE project_id = $1 AND id = ANY($2)
         RETURNING id::text, name, cardinality(tags)",
        kind.table
    );
    let mut transaction = context.postgres.begin().await?;
    let changed: Vec<(String, String, i32)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(access.team.project_id)
        .bind(&change.ids)
        .bind(change.tags_action.map(TagsAction::name))
        .bind(&tags)
        .bind(change.verified)
        .bind(change.hidden)
        .fetch_all(&mut *transaction)
        .await?;
    if let Some((_, name, _)) = changed.iter().find(|(_, _, tags)| *tags > 100) {
        let detail = format!("'{name}' would have more than 100 tags.");
        return Err(ApiError::invalid("tags", detail));
    }
    for (id, name, _) in &changed {
        let entry = Entry {
            organization: access.team.organization_id,
            team: Some(access.team.id),
            user: access.user_id,
            scope: kind.scope,
            item: id,
            action: "changed",
            detail: json!({"name": name}),
        };
        activity::record(&mut transaction, entry).await?;
    }
    transaction.commit().await?;
    Ok(Json(BulkChanged {
        updated: changed.len(),
    }))
}

async fn tags_of(
    context: &Context,
    team: i64,
    headers: &HeaderMap,
    kind: &Kind,
) -> Result<Json<Tags>, ApiError> {
    let access = context.auth.team(headers, TeamId(team), READ).await?;
    let sql = format!(
        "SELECT DISTINCT unnest(tags) AS tag FROM {} WHERE project_id = $1 ORDER BY tag LIMIT 1000",
        kind.table
    );
    let results = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(access.team.project_id)
        .fetch_all(&context.postgres)
        .await?;
    Ok(Json(Tags { results }))
}

/// Changes tags and states of many events.
#[utoipa::path(post, path = "/api/projects/{team_id}/event_definitions/bulk_update",
    operation_id = "updateEventDefinitions", tag = TAG, params(("team_id" = i64, Path)),
    request_body = BulkChange,
    responses((status = 200, body = BulkChanged), (status = 400, body = ErrorBody)))]
pub async fn events(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(input): Input<BulkChange>,
) -> Result<Json<BulkChanged>, ApiError> {
    change(&context, team, &headers, &EVENTS, input).await
}

/// Changes tags and states of many properties.
#[utoipa::path(post, path = "/api/projects/{team_id}/property_definitions/bulk_update",
    operation_id = "updatePropertyDefinitions", tag = TAG, params(("team_id" = i64, Path)),
    request_body = BulkChange,
    responses((status = 200, body = BulkChanged), (status = 400, body = ErrorBody)))]
pub async fn properties(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(input): Input<BulkChange>,
) -> Result<Json<BulkChanged>, ApiError> {
    change(&context, team, &headers, &PROPERTIES, input).await
}

/// All tags that events have.
#[utoipa::path(get, path = "/api/projects/{team_id}/event_definitions/tags",
    operation_id = "listEventDefinitionTags", tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Tags)))]
pub async fn event_tags(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Tags>, ApiError> {
    tags_of(&context, team, &headers, &EVENTS).await
}

/// All tags that properties have.
#[utoipa::path(get, path = "/api/projects/{team_id}/property_definitions/tags",
    operation_id = "listPropertyDefinitionTags", tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Tags)))]
pub async fn property_tags(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Tags>, ApiError> {
    tags_of(&context, team, &headers, &PROPERTIES).await
}
