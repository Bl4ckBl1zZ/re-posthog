//! Rules, by kind: `grouping`, `suppression`, `assignment`, `severity` and `tag`.

use std::collections::HashMap;

use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::Row as _;
use utoipa::ToSchema;
use uuid::Uuid;

use super::issues::{Assignee, Severity, Success, check_tag};
use super::{Body, ErrorItemIds, READ, WRITE, check_text, read_body, record};
use crate::rules;

const SCOPE: &str = "ErrorTrackingRule";
const MAX_RULES: i64 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, ToSchema)]
pub enum Kind {
    #[serde(rename = "grouping_rules")]
    Grouping,
    #[serde(rename = "suppression_rules")]
    Suppression,
    #[serde(rename = "assignment_rules")]
    Assignment,
    #[serde(rename = "severity_rules")]
    Severity,
    #[serde(rename = "tag_rules")]
    Tag,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Grouping => "grouping",
            Self::Suppression => "suppression",
            Self::Assignment => "assignment",
            Self::Severity => "severity",
            Self::Tag => "tag",
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorRule {
    id: Uuid,
    /// A property group: `{"type": "AND", "values": [...]}`.
    #[schema(value_type = Object)]
    filters: Value,
    description: String,
    assignee: Option<Assignee>,
    /// Of suppression: the part that is dropped, from 0 to 1.
    sampling_rate: f64,
    /// Of severity rules.
    severity: Option<Severity>,
    /// Of tag rules.
    tag: Option<String>,
    order_key: i32,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RuleList {
    results: Vec<ErrorRule>,
}

/// What is missing stays as it is.
#[derive(Debug, Deserialize, ToSchema)]
pub struct RuleInput {
    #[schema(value_type = Option<Object>)]
    filters: Option<Value>,
    description: Option<String>,
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<Assignee>)]
    assignee: Option<Option<Assignee>>,
    sampling_rate: Option<f64>,
    severity: Option<Severity>,
    tag: Option<String>,
}

/// Tells null from a missing field.
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer).map(Some)
}

impl RuleInput {
    /// Gives the person to assign, if that changes.
    async fn check(
        &self,
        context: &Context,
        team: TeamId,
        (kind, id): (Kind, Option<Uuid>),
    ) -> Result<Option<Option<i64>>, ApiError> {
        if let Some(filters) = &self.filters {
            let wrong = |detail| ApiError::invalid("filters", detail);
            let checked = rules::check(&context.postgres, team, id, filters).await?;
            checked.map_err(wrong)?;
            if filters.to_string().contains("\\u0000") {
                return Err(ApiError::invalid("filters", "NUL is not allowed."));
            }
        }
        check_text(
            "description",
            self.description.as_deref().unwrap_or_default(),
            1000,
        )?;
        if self
            .sampling_rate
            .is_some_and(|rate| !(0.0..=1.0).contains(&rate))
        {
            return Err(ApiError::invalid("sampling_rate", "From 0 to 1."));
        }
        if self.severity.is_some() && kind != Kind::Severity {
            return Err(ApiError::invalid("severity", "Only for severity rules."));
        }
        match &self.tag {
            Some(_) if kind != Kind::Tag => {
                return Err(ApiError::invalid("tag", "Only for tag rules."));
            }
            Some(tag) => {
                check_tag(tag)?;
            }
            None => {}
        }
        Ok(match &self.assignee {
            Some(Some(_)) if !matches!(kind, Kind::Grouping | Kind::Assignment) => {
                return Err(ApiError::invalid(
                    "assignee",
                    "Rules of this kind have no assignee.",
                ));
            }
            Some(Some(assignee)) => Some(Some(assignee.check(context, team).await?)),
            Some(None) => Some(None),
            None => None,
        })
    }
}

async fn find(
    db: impl sqlx::PgExecutor<'_>,
    team: TeamId,
    kind: Kind,
    id: Option<Uuid>,
) -> Result<Vec<ErrorRule>, ApiError> {
    let rows = sqlx::query(
        "SELECT id, filters, description, assignee_id, sampling_rate, severity, tag, \
             order_key, created_at, updated_at \
         FROM error_rules WHERE team_id = $1 AND kind = $2 AND ($3::uuid IS NULL OR id = $3) \
         ORDER BY order_key, created_at, id",
    )
    .bind(team)
    .bind(kind.name())
    .bind(id)
    .fetch_all(db)
    .await?;
    let rules = rows.into_iter().map(|row| {
        let assignee: Option<i64> = row.try_get("assignee_id")?;
        let severity: Option<String> = row.try_get("severity")?;
        Ok(ErrorRule {
            id: row.try_get("id")?,
            filters: row.try_get("filters")?,
            description: row.try_get("description")?,
            assignee: assignee.map(Assignee::user),
            sampling_rate: row.try_get("sampling_rate")?,
            severity: severity.as_deref().and_then(Severity::read),
            tag: row.try_get("tag")?,
            order_key: row.try_get("order_key")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    });
    rules.collect()
}

/// Lists the rules of a kind, in the order in which they are tried.
#[utoipa::path(get, path = "/api/projects/{team_id}/error_tracking/rules/{kind}",
    operation_id = "listErrorRules", tag = "error_tracking",
    params(("team_id" = i64, Path), ("kind" = inline(Kind), Path)),
    responses((status = 200, body = RuleList), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Path((team, kind)): Path<(TeamId, Kind)>,
    headers: HeaderMap,
) -> Result<Json<RuleList>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    let results = find(&context.postgres, team, kind, None).await?;
    Ok(Json(RuleList { results }))
}

/// Makes a rule. It is tried after the others.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/rules/{kind}",
    operation_id = "createErrorRule", tag = "error_tracking",
    params(("team_id" = i64, Path), ("kind" = inline(Kind), Path)), request_body = RuleInput,
    responses((status = 201, body = ErrorRule), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn create(
    State(context): State<Context>,
    Path((team, kind)): Path<(TeamId, Kind)>,
    headers: HeaderMap,
    body: Body<RuleInput>,
) -> Result<(StatusCode, Json<ErrorRule>), ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let team = access.team.id;
    let input = read_body(body)?;
    let assignee = input.check(&context, team, (kind, None)).await?.flatten();
    let filters = input.filters.as_ref();
    let filters = filters.ok_or_else(|| ApiError::invalid("filters", "Add a filter."))?;
    if kind == Kind::Assignment && assignee.is_none() {
        return Err(ApiError::invalid("assignee", "Pick somebody."));
    }
    if kind == Kind::Severity && input.severity.is_none() {
        return Err(ApiError::invalid("severity", "Pick a severity."));
    }
    if kind == Kind::Tag && input.tag.is_none() {
        return Err(ApiError::invalid("tag", "Enter a tag."));
    }
    let mut transaction = context.postgres.begin().await?;
    let id: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO error_rules (team_id, kind, filters, description, assignee_id, \
             sampling_rate, severity, tag, order_key) \
         SELECT $1, $2, $3, $4, $5, $6, $8, $9, coalesce(max(order_key), -1) + 1 FROM error_rules \
         WHERE team_id = $1 AND kind = $2 HAVING count(*) < $7 RETURNING id",
    )
    .bind(team)
    .bind(kind.name())
    .bind(filters)
    .bind(input.description.unwrap_or_default())
    .bind(assignee)
    .bind(input.sampling_rate.unwrap_or(1.0))
    .bind(MAX_RULES)
    .bind(input.severity.map(Severity::name))
    .bind(input.tag.as_deref().map(str::trim))
    .fetch_optional(&mut *transaction)
    .await?;
    let Some(id) = id else {
        let detail = format!("At most {MAX_RULES} rules of a kind.");
        return Err(ApiError::invalid("filters", detail));
    };
    let item = (SCOPE, &*id.to_string());
    let detail = json!({ "kind": kind.name() });
    record(&mut transaction, &access, item, "created", detail).await?;
    let rule = find(&mut *transaction, team, kind, Some(id)).await?.pop();
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(rule.ok_or(ApiError::NotFound)?)))
}

/// Changes a rule. Events that are stored already stay as they are.
#[utoipa::path(patch, path = "/api/projects/{team_id}/error_tracking/rules/{kind}/{id}",
    operation_id = "updateErrorRule", tag = "error_tracking",
    params(("team_id" = i64, Path), ("kind" = inline(Kind), Path), ("id" = Uuid, Path)),
    request_body = RuleInput,
    responses((status = 200, body = ErrorRule), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn update(
    State(context): State<Context>,
    Path((team, kind, id)): Path<(TeamId, Kind, Uuid)>,
    headers: HeaderMap,
    body: Body<RuleInput>,
) -> Result<Json<ErrorRule>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let team = access.team.id;
    let input = read_body(body)?;
    let assignee = input.check(&context, team, (kind, Some(id))).await?;
    if kind == Kind::Assignment && assignee == Some(None) {
        return Err(ApiError::invalid("assignee", "Pick somebody."));
    }
    let mut transaction = context.postgres.begin().await?;
    let done = sqlx::query(
        "UPDATE error_rules SET filters = coalesce($4, filters), \
             description = coalesce($5, description), \
             assignee_id = CASE WHEN $6 THEN $7 ELSE assignee_id END, \
             sampling_rate = coalesce($8, sampling_rate), severity = coalesce($9, severity), \
             tag = coalesce($10, tag), updated_at = now() \
         WHERE team_id = $1 AND kind = $2 AND id = $3",
    )
    .bind(team)
    .bind(kind.name())
    .bind(id)
    .bind(input.filters)
    .bind(input.description)
    .bind(assignee.is_some())
    .bind(assignee.flatten())
    .bind(input.sampling_rate)
    .bind(input.severity.map(Severity::name))
    .bind(input.tag.as_deref().map(str::trim))
    .execute(&mut *transaction)
    .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let item = (SCOPE, &*id.to_string());
    let detail = json!({ "kind": kind.name() });
    record(&mut transaction, &access, item, "updated", detail).await?;
    let rule = find(&mut *transaction, team, kind, Some(id)).await?.pop();
    transaction.commit().await?;
    Ok(Json(rule.ok_or(ApiError::NotFound)?))
}

/// Deletes a rule.
#[utoipa::path(delete, path = "/api/projects/{team_id}/error_tracking/rules/{kind}/{id}",
    operation_id = "deleteErrorRule", tag = "error_tracking",
    params(("team_id" = i64, Path), ("kind" = inline(Kind), Path), ("id" = Uuid, Path)),
    responses((status = 204), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn delete(
    State(context): State<Context>,
    Path((team, kind, id)): Path<(TeamId, Kind, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let mut transaction = context.postgres.begin().await?;
    let done = sqlx::query("DELETE FROM error_rules WHERE team_id = $1 AND kind = $2 AND id = $3")
        .bind(access.team.id)
        .bind(kind.name())
        .bind(id)
        .execute(&mut *transaction)
        .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let item = (SCOPE, &*id.to_string());
    let detail = json!({ "kind": kind.name() });
    record(&mut transaction, &access, item, "deleted", detail).await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes several rules of a kind.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/rules/{kind}/bulk_delete",
    operation_id = "bulkDeleteErrorRules", tag = "error_tracking",
    params(("team_id" = i64, Path), ("kind" = inline(Kind), Path)), request_body = ErrorItemIds,
    responses((status = 200, body = Success), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn delete_many(
    State(context): State<Context>,
    Path((team, kind)): Path<(TeamId, Kind)>,
    headers: HeaderMap,
    body: Body<ErrorItemIds>,
) -> Result<Json<Success>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let ids = ErrorItemIds::read(body)?;
    let mut transaction = context.postgres.begin().await?;
    let deleted: Vec<Uuid> = sqlx::query_scalar(
        "DELETE FROM error_rules WHERE team_id = $1 AND kind = $2 AND id = ANY($3) RETURNING id",
    )
    .bind(access.team.id)
    .bind(kind.name())
    .bind(ids)
    .fetch_all(&mut *transaction)
    .await?;
    for id in deleted {
        let item = (SCOPE, &*id.to_string());
        let detail = json!({ "kind": kind.name() });
        record(&mut transaction, &access, item, "deleted", detail).await?;
    }
    transaction.commit().await?;
    Ok(Json(Success { success: true }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct Reorder {
    /// New places by the id of the rule.
    orders: HashMap<Uuid, i32>,
}

/// Changes the order in which rules are tried. The first that fits counts.
#[utoipa::path(patch, path = "/api/projects/{team_id}/error_tracking/rules/{kind}/reorder",
    operation_id = "reorderErrorRules", tag = "error_tracking",
    params(("team_id" = i64, Path), ("kind" = inline(Kind), Path)), request_body = Reorder,
    responses((status = 200, body = RuleList), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn reorder(
    State(context): State<Context>,
    Path((team, kind)): Path<(TeamId, Kind)>,
    headers: HeaderMap,
    body: Body<Reorder>,
) -> Result<Json<RuleList>, ApiError> {
    let team = context.auth.team(&headers, team, WRITE).await?.team.id;
    let (ids, places): (Vec<Uuid>, Vec<i32>) = read_body(body)?.orders.into_iter().unzip();
    sqlx::query(
        "UPDATE error_rules r SET order_key = o.place, updated_at = now() \
         FROM unnest($3::uuid[], $4::int[]) AS o (id, place) \
         WHERE r.team_id = $1 AND r.kind = $2 AND r.id = o.id",
    )
    .bind(team)
    .bind(kind.name())
    .bind(ids)
    .bind(places)
    .execute(&context.postgres)
    .await?;
    let results = find(&context.postgres, team, kind, None).await?;
    Ok(Json(RuleList { results }))
}
