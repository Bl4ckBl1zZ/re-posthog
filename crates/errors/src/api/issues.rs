//! One issue, and changes to issues. What happened is in `queries.rs`.

use app_core::auth::TeamAccess;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use super::{Body, READ, WRITE, check_assignee, check_text, read_body, record};
use crate::messages::{self, Change};

const SCOPE: &str = "ErrorTrackingIssue";
const MAX_ISSUES: usize = 1000;
/// Of one issue.
const MAX_LINKS: i64 = 50;
/// Of a tag, as in PostHog.
const MAX_TAG: usize = 128;
/// What an [`IssueRow`] has, from `error_issues i`.
pub const COLUMNS: &str = "i.id, i.name, i.description, i.status, i.severity, i.assignee_id, \
    i.first_seen, i.resolved_at, ARRAY(SELECT t.name FROM error_issue_tags t \
    WHERE t.issue_id = i.id AND NOT t.is_removed ORDER BY t.name) AS tags";

/// Gives it without spaces around it.
pub fn check_tag(tag: &str) -> Result<&str, ApiError> {
    check_text("tag", tag, MAX_TAG)?;
    match tag.trim() {
        "" => Err(ApiError::invalid("tag", "Enter a tag.")),
        tag => Ok(tag),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Active,
    Resolved,
    Suppressed,
}

impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Resolved => "resolved",
            Self::Suppressed => "suppressed",
        }
    }

    pub fn read(name: &str) -> Self {
        match name {
            "resolved" => Self::Resolved,
            "suppressed" => Self::Suppressed,
            _ => Self::Active,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Low,
    Medium,
    High,
    Critical,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }

    pub fn read(name: &str) -> Option<Self> {
        let all = [Self::Low, Self::Medium, Self::High, Self::Critical];
        all.into_iter().find(|one| one.name() == name)
    }
}

/// As in PostHog, though only people can be assigned.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Assignee {
    /// `user`
    #[serde(rename = "type")]
    pub kind: String,
    pub id: i64,
}

impl Assignee {
    pub fn user(id: i64) -> Self {
        let kind = "user".to_owned();
        Self { kind, id }
    }

    pub async fn check(&self, context: &Context, team: TeamId) -> Result<i64, ApiError> {
        if self.kind != "user" {
            return Err(ApiError::invalid(
                "assignee",
                "Only people can be assigned.",
            ));
        }
        check_assignee(context, team, self.id).await?;
        Ok(self.id)
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Issue {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub status: Status,
    /// None: nobody said.
    pub severity: Option<Severity>,
    pub assignee: Option<Assignee>,
    pub first_seen: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub tags: Vec<String>,
}

#[derive(sqlx::FromRow)]
pub struct IssueRow {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub status: String,
    pub severity: Option<String>,
    pub assignee_id: Option<i64>,
    pub first_seen: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub tags: Vec<String>,
}

impl From<IssueRow> for Issue {
    fn from(row: IssueRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            description: row.description,
            status: Status::read(&row.status),
            severity: row.severity.as_deref().and_then(Severity::read),
            assignee: row.assignee_id.map(Assignee::user),
            first_seen: row.first_seen,
            resolved_at: row.resolved_at,
            tags: row.tags,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IssueFingerprint {
    pub fingerprint: String,
    pub first_seen: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IssueDetail {
    /// Another one than asked for, if that was merged into it.
    #[serde(flatten)]
    pub issue: Issue,
    pub fingerprints: Vec<IssueFingerprint>,
    /// Tickets in other tools, the oldest first.
    pub links: Vec<IssueLink>,
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct IssueLink {
    pub id: Uuid,
    pub url: String,
    pub created_at: DateTime<Utc>,
}

/// The issue, or the one that it was merged into.
pub async fn find(context: &Context, team: TeamId, id: Uuid) -> Result<Issue, ApiError> {
    let sql = format!(
        "SELECT {COLUMNS} FROM error_issues i WHERE i.team_id = $1 AND i.id = coalesce( \
             (SELECT into_id FROM error_merged_issues WHERE team_id = $1 AND id = $2), $2)"
    );
    let row: IssueRow = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(team)
        .bind(id)
        .fetch_one(&context.postgres)
        .await?;
    Ok(row.into())
}

async fn detail(context: &Context, team: TeamId, id: Uuid) -> Result<IssueDetail, ApiError> {
    let issue = find(context, team, id).await?;
    let fingerprints: Vec<(String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT fingerprint, first_seen FROM error_fingerprints \
         WHERE team_id = $1 AND issue_id = $2 ORDER BY first_seen, fingerprint",
    )
    .bind(team)
    .bind(issue.id)
    .fetch_all(&context.postgres)
    .await?;
    let fingerprints = fingerprints
        .into_iter()
        .map(|(fingerprint, first_seen)| IssueFingerprint {
            fingerprint,
            first_seen,
        });
    let links = sqlx::query_as(
        "SELECT id, url, created_at FROM error_issue_links \
         WHERE team_id = $1 AND issue_id = $2 ORDER BY created_at, id",
    )
    .bind(team)
    .bind(issue.id)
    .fetch_all(&context.postgres)
    .await?;
    Ok(IssueDetail {
        issue,
        fingerprints: fingerprints.collect(),
        links,
    })
}

/// Shows an issue.
#[utoipa::path(get, path = "/api/projects/{team_id}/error_tracking/issues/{id}",
    operation_id = "getErrorIssue", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = IssueDetail), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(context): State<Context>,
    Path((team, id)): Path<(TeamId, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<IssueDetail>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    Ok(Json(detail(&context, team, id).await?))
}

/// What is missing stays as it is.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct IssueChange {
    status: Option<Status>,
    name: Option<String>,
    description: Option<String>,
}

/// Changes an issue.
#[utoipa::path(patch, path = "/api/projects/{team_id}/error_tracking/issues/{id}",
    operation_id = "updateErrorIssue", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = IssueChange,
    responses((status = 200, body = IssueDetail), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn update(
    State(context): State<Context>,
    Path((team, id)): Path<(TeamId, Uuid)>,
    headers: HeaderMap,
    body: Body<IssueChange>,
) -> Result<Json<IssueDetail>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let change = read_body(body)?;
    check_text("name", change.name.as_deref().unwrap_or_default(), 400)?;
    check_text(
        "description",
        change.description.as_deref().unwrap_or_default(),
        10_000,
    )?;
    let id = find(&context, access.team.id, id).await?.id;
    let mut transaction = context.postgres.begin().await?;
    if let Some(status) = change.status {
        set_status(&context, &mut transaction, &access, &[id], status).await?;
    }
    if change.name.is_some() || change.description.is_some() {
        sqlx::query(
            "UPDATE error_issues SET name = coalesce($3, name), \
                 description = coalesce($4, description) WHERE team_id = $1 AND id = $2",
        )
        .bind(access.team.id)
        .bind(id)
        .bind(&change.name)
        .bind(&change.description)
        .execute(&mut *transaction)
        .await?;
        let fields = [
            ("name", change.name.is_some()),
            ("description", change.description.is_some()),
        ];
        let fields = fields.iter().filter(|(_, changed)| *changed);
        let fields: Vec<_> = fields.map(|(name, _)| name).collect();
        let item = (SCOPE, &*id.to_string());
        let detail = json!({ "fields": fields });
        record(&mut transaction, &access, item, "updated", detail).await?;
    }
    transaction.commit().await?;
    Ok(Json(detail(&context, access.team.id, id).await?))
}

async fn set_status(
    context: &Context,
    db: &mut PgConnection,
    access: &TeamAccess,
    ids: &[Uuid],
    status: Status,
) -> Result<(), ApiError> {
    let changed: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE error_issues SET status = $3, \
             resolved_at = CASE WHEN $3 = 'resolved' THEN now() END \
         WHERE team_id = $1 AND id = ANY($2) AND status <> $3 RETURNING id",
    )
    .bind(access.team.id)
    .bind(ids)
    .bind(status.name())
    .fetch_all(&mut *db)
    .await?;
    for id in changed {
        if status == Status::Active {
            messages::send(context, db, access.team.id, id, Change::Reopened(None)).await?;
        }
        let detail = json!({"fields": ["status"], "status": status});
        record(db, access, (SCOPE, &id.to_string()), "updated", detail).await?;
    }
    Ok(())
}

async fn set_severity(
    db: &mut PgConnection,
    access: &TeamAccess,
    ids: &[Uuid],
    severity: Option<Severity>,
) -> Result<(), ApiError> {
    let changed: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE error_issues SET severity = $3 \
         WHERE team_id = $1 AND id = ANY($2) AND severity IS DISTINCT FROM $3 RETURNING id",
    )
    .bind(access.team.id)
    .bind(ids)
    .bind(severity.map(Severity::name))
    .fetch_all(&mut *db)
    .await?;
    for id in changed {
        let detail = json!({"fields": ["severity"], "severity": severity});
        record(db, access, (SCOPE, &id.to_string()), "updated", detail).await?;
    }
    Ok(())
}

/// Adds a tag or takes it away. Rules do not bring back what a person took away.
async fn set_tag(
    db: &mut PgConnection,
    access: &TeamAccess,
    ids: &[Uuid],
    (tag, is_removed): (&str, bool),
) -> Result<(), ApiError> {
    let changed: Vec<Uuid> = sqlx::query_scalar(
        "INSERT INTO error_issue_tags AS t (team_id, issue_id, name, is_removed) \
         SELECT i.team_id, i.id, $3, $4 FROM error_issues i \
         WHERE i.team_id = $1 AND i.id = ANY($2) AND (NOT $4 OR EXISTS ( \
             SELECT FROM error_issue_tags o WHERE o.issue_id = i.id AND o.name = $3)) \
         ORDER BY i.id ON CONFLICT (issue_id, name) DO UPDATE SET is_removed = $4 \
             WHERE t.is_removed <> $4 RETURNING issue_id",
    )
    .bind(access.team.id)
    .bind(ids)
    .bind(tag)
    .bind(is_removed)
    .fetch_all(&mut *db)
    .await?;
    for id in changed {
        let detail = json!({"fields": ["tags"], "is_removed": is_removed});
        record(db, access, (SCOPE, &id.to_string()), "updated", detail).await?;
    }
    Ok(())
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TagList {
    results: Vec<String>,
}

/// Lists the tags that issues have or that rules give.
#[utoipa::path(get, path = "/api/projects/{team_id}/error_tracking/tags",
    operation_id = "listErrorTags", tag = "error_tracking", params(("team_id" = i64, Path)),
    responses((status = 200, body = TagList), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn tags(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
) -> Result<Json<TagList>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    let results = sqlx::query_scalar(
        "SELECT name FROM error_issue_tags WHERE team_id = $1 AND NOT is_removed \
         UNION SELECT tag FROM error_rules WHERE team_id = $1 AND kind = 'tag' \
             AND tag IS NOT NULL \
         ORDER BY 1 LIMIT 1000",
    )
    .bind(team)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(TagList { results }))
}

async fn set_assignee(
    db: &mut PgConnection,
    access: &TeamAccess,
    ids: &[Uuid],
    assignee: Option<i64>,
) -> Result<(), ApiError> {
    let changed: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE error_issues SET assignee_id = $3 \
         WHERE team_id = $1 AND id = ANY($2) AND assignee_id IS DISTINCT FROM $3 RETURNING id",
    )
    .bind(access.team.id)
    .bind(ids)
    .bind(assignee)
    .fetch_all(&mut *db)
    .await?;
    for id in changed {
        let detail = json!({"fields": ["assignee"], "assignee": assignee});
        record(db, access, (SCOPE, &id.to_string()), "assigned", detail).await?;
    }
    Ok(())
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct Assignment {
    /// None: nobody.
    assignee: Option<Assignee>,
}

/// Assigns an issue to somebody, or to nobody.
#[utoipa::path(patch, path = "/api/projects/{team_id}/error_tracking/issues/{id}/assign",
    operation_id = "assignErrorIssue", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = Assignment,
    responses((status = 200, body = IssueDetail), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn assign(
    State(context): State<Context>,
    Path((team, id)): Path<(TeamId, Uuid)>,
    headers: HeaderMap,
    body: Body<Assignment>,
) -> Result<Json<IssueDetail>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let team = access.team.id;
    let assignee = match read_body(body)?.assignee {
        Some(assignee) => Some(assignee.check(&context, team).await?),
        None => None,
    };
    let id = find(&context, team, id).await?.id;
    let mut transaction = context.postgres.begin().await?;
    set_assignee(&mut transaction, &access, &[id], assignee).await?;
    transaction.commit().await?;
    Ok(Json(detail(&context, team, id).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct Merge {
    /// They end, and all of their events belong to the issue in the address.
    ids: Vec<Uuid>,
}

/// Merges other issues into this one.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/issues/{id}/merge",
    operation_id = "mergeErrorIssues", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = Merge,
    responses((status = 200, body = IssueDetail), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn merge(
    State(context): State<Context>,
    Path((team, id)): Path<(TeamId, Uuid)>,
    headers: HeaderMap,
    body: Body<Merge>,
) -> Result<Json<IssueDetail>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let team = access.team.id;
    let mut others = read_body(body)?.ids;
    let id = find(&context, team, id).await?.id;
    others.retain(|other| *other != id);
    others.sort_unstable();
    others.dedup();
    if others.is_empty() || others.len() > MAX_ISSUES {
        return Err(ApiError::invalid("ids", "Pick the issues to merge."));
    }
    let mut transaction = context.postgres.begin().await?;
    let all: Vec<Uuid> = others.iter().copied().chain([id]).collect();
    // In one order, so that two merges do not wait for each other.
    let locked: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM error_issues WHERE team_id = $1 AND id = ANY($2) ORDER BY id FOR UPDATE",
    )
    .bind(team)
    .bind(&all)
    .fetch_all(&mut *transaction)
    .await?;
    if locked.len() != all.len() {
        return Err(ApiError::NotFound);
    }
    for sql in [
        "UPDATE error_issues SET first_seen = (SELECT min(first_seen) FROM error_issues \
             WHERE team_id = $1 AND (id = ANY($2) OR id = $3)) WHERE team_id = $1 AND id = $3",
        "UPDATE error_fingerprints SET issue_id = $3, is_moved = true \
             WHERE team_id = $1 AND issue_id = ANY($2)",
        "INSERT INTO error_issue_tags (team_id, issue_id, name) \
             SELECT DISTINCT team_id, $3::uuid, name FROM error_issue_tags \
             WHERE team_id = $1 AND issue_id = ANY($2) AND NOT is_removed ON CONFLICT DO NOTHING",
        "INSERT INTO error_issue_links (id, team_id, issue_id, url, created_at) \
             SELECT gen_random_uuid(), $1, $3, url, min(created_at) FROM error_issue_links \
             WHERE team_id = $1 AND issue_id = ANY($2) GROUP BY url ON CONFLICT DO NOTHING",
        "UPDATE error_spike_events SET issue_id = $3 WHERE team_id = $1 AND issue_id = ANY($2)",
        "UPDATE error_merged_issues SET into_id = $3 WHERE team_id = $1 AND into_id = ANY($2)",
        "INSERT INTO error_merged_issues (team_id, id, into_id) SELECT $1, unnest($2), $3 \
             ON CONFLICT (team_id, id) DO UPDATE SET into_id = excluded.into_id",
        "DELETE FROM error_issues WHERE team_id = $1 AND id = ANY($2) AND id <> $3",
    ] {
        let step = sqlx::query(sql).bind(team).bind(&others).bind(id);
        step.execute(&mut *transaction).await?;
    }
    let item = (SCOPE, &*id.to_string());
    record(
        &mut transaction,
        &access,
        item,
        "merged",
        json!({ "ids": others }),
    )
    .await?;
    transaction.commit().await?;
    Ok(Json(detail(&context, team, id).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct Split {
    /// Each becomes an issue of its own.
    fingerprints: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SplitResult {
    new_issue_ids: Vec<Uuid>,
}

/// Takes fingerprints out of an issue.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/issues/{id}/split",
    operation_id = "splitErrorIssue", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = Split,
    responses((status = 200, body = SplitResult), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn split(
    State(context): State<Context>,
    Path((team, id)): Path<(TeamId, Uuid)>,
    headers: HeaderMap,
    body: Body<Split>,
) -> Result<Json<SplitResult>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let team = access.team.id;
    let mut wanted = read_body(body)?.fingerprints;
    wanted.sort_unstable();
    wanted.dedup();
    let issue = find(&context, team, id).await?;
    let mut transaction = context.postgres.begin().await?;
    let all: Vec<(String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT fingerprint, first_seen FROM error_fingerprints \
         WHERE team_id = $1 AND issue_id = $2 ORDER BY fingerprint FOR UPDATE",
    )
    .bind(team)
    .bind(issue.id)
    .fetch_all(&mut *transaction)
    .await?;
    let taken = all.iter().filter(|(name, _)| wanted.contains(name));
    let taken: Vec<_> = taken.collect();
    if taken.is_empty() || taken.len() != wanted.len() || taken.len() == all.len() {
        let detail = "Pick some of the fingerprints of the issue, but not all.";
        return Err(ApiError::invalid("fingerprints", detail));
    }
    let mut new = vec![];
    for (fingerprint, first_seen) in taken {
        let id = Uuid::now_v7();
        // Not announced: a person made it from exceptions that are known.
        sqlx::query(
            "INSERT INTO error_issues (id, team_id, name, description, first_seen, severity) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(team)
        .bind(&issue.name)
        .bind(&issue.description)
        .bind(first_seen)
        .bind(issue.severity.map(Severity::name))
        .execute(&mut *transaction)
        .await?;
        sqlx::query(
            "INSERT INTO error_issue_tags (team_id, issue_id, name, is_removed) \
             SELECT team_id, $3, name, is_removed FROM error_issue_tags \
             WHERE team_id = $1 AND issue_id = $2",
        )
        .bind(team)
        .bind(issue.id)
        .bind(id)
        .execute(&mut *transaction)
        .await?;
        sqlx::query(
            "UPDATE error_fingerprints SET issue_id = $3, is_moved = true \
             WHERE team_id = $1 AND fingerprint = $2",
        )
        .bind(team)
        .bind(fingerprint)
        .bind(id)
        .execute(&mut *transaction)
        .await?;
        new.push(id);
    }
    let item = (SCOPE, &*issue.id.to_string());
    let detail = json!({ "new_issue_ids": new });
    record(&mut transaction, &access, item, "split", detail).await?;
    transaction.commit().await?;
    Ok(Json(SplitResult { new_issue_ids: new }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewLink {
    /// Address of a ticket. It starts with `http://` or `https://`.
    url: String,
}

fn check_link(url: &str) -> Result<String, ApiError> {
    check_text("url", url, 2000)?;
    let wrong = || ApiError::invalid("url", "Enter an address that starts with https://.");
    let url = reqwest::Url::parse(url.trim()).map_err(|_| wrong())?;
    let has_name = !url.username().is_empty() || url.password().is_some();
    if !["http", "https"].contains(&url.scheme()) || !url.has_host() || has_name {
        return Err(wrong());
    }
    let url: String = url.into();
    // Some characters take more room now.
    check_text("url", &url, 2000)?;
    Ok(url)
}

/// Adds the address of a ticket in another tool.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/issues/{id}/links",
    operation_id = "addErrorIssueLink", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = NewLink,
    responses((status = 200, body = IssueDetail), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn add_link(
    State(context): State<Context>,
    Path((team, id)): Path<(TeamId, Uuid)>,
    headers: HeaderMap,
    body: Body<NewLink>,
) -> Result<Json<IssueDetail>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let team = access.team.id;
    let url = check_link(&read_body(body)?.url)?;
    let id = find(&context, team, id).await?.id;
    let mut transaction = context.postgres.begin().await?;
    // The lock makes two at the same time count one after the other.
    sqlx::query("SELECT FROM error_issues WHERE team_id = $1 AND id = $2 FOR UPDATE")
        .bind(team)
        .bind(id)
        .execute(&mut *transaction)
        .await?;
    let (count, is_known): (i64, bool) = sqlx::query_as(
        "SELECT count(*), coalesce(bool_or(url = $2), false) FROM error_issue_links \
         WHERE issue_id = $1",
    )
    .bind(id)
    .bind(&url)
    .fetch_one(&mut *transaction)
    .await?;
    if !is_known {
        if count >= MAX_LINKS {
            let detail = format!("At most {MAX_LINKS} links.");
            return Err(ApiError::invalid("url", detail));
        }
        sqlx::query(
            "INSERT INTO error_issue_links (id, team_id, issue_id, url) VALUES ($1, $2, $3, $4)",
        )
        .bind(Uuid::now_v7())
        .bind(team)
        .bind(id)
        .bind(url)
        .execute(&mut *transaction)
        .await?;
        let fields = json!({"fields": ["links"]});
        let item = (SCOPE, &*id.to_string());
        record(&mut transaction, &access, item, "updated", fields).await?;
    }
    transaction.commit().await?;
    Ok(Json(detail(&context, team, id).await?))
}

/// Takes the address of a ticket away. The ticket stays.
#[utoipa::path(delete,
    path = "/api/projects/{team_id}/error_tracking/issues/{id}/links/{link_id}",
    operation_id = "removeErrorIssueLink", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path), ("link_id" = Uuid, Path)),
    responses((status = 200, body = IssueDetail), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn remove_link(
    State(context): State<Context>,
    Path((team, id, link)): Path<(TeamId, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<IssueDetail>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let team = access.team.id;
    let id = find(&context, team, id).await?.id;
    let mut transaction = context.postgres.begin().await?;
    let done = sqlx::query(
        "DELETE FROM error_issue_links WHERE team_id = $1 AND issue_id = $2 AND id = $3",
    )
    .bind(team)
    .bind(id)
    .bind(link)
    .execute(&mut *transaction)
    .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let fields = json!({"fields": ["links"]});
    let item = (SCOPE, &*id.to_string());
    record(&mut transaction, &access, item, "updated", fields).await?;
    transaction.commit().await?;
    Ok(Json(detail(&context, team, id).await?))
}

/// One of `status`, `severity`, `assignee` and `tag`, as `action` says.
#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkChange {
    /// `set_status`, `set_severity`, `assign`, `add_tag` or `remove_tag`
    action: String,
    ids: Vec<Uuid>,
    status: Option<Status>,
    /// None: takes it away.
    severity: Option<Severity>,
    assignee: Option<Assignee>,
    tag: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Success {
    pub success: bool,
}

/// Changes many issues.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/issues/bulk",
    operation_id = "bulkUpdateErrorIssues", tag = "error_tracking",
    params(("team_id" = i64, Path)), request_body = BulkChange,
    responses((status = 200, body = Success), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn bulk(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Body<BulkChange>,
) -> Result<Json<Success>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let change = read_body(body)?;
    if change.ids.is_empty() || change.ids.len() > MAX_ISSUES {
        let detail = format!("Pick up to {MAX_ISSUES} issues.");
        return Err(ApiError::invalid("ids", detail));
    }
    let assignee = match change.assignee.filter(|_| change.action == "assign") {
        Some(assignee) => Some(assignee.check(&context, access.team.id).await?),
        None => None,
    };
    let mut transaction = context.postgres.begin().await?;
    match (change.action.as_str(), change.status) {
        ("set_status", Some(status)) => {
            set_status(&context, &mut transaction, &access, &change.ids, status).await?;
        }
        ("set_status", None) => return Err(ApiError::invalid("status", "Pick a status.")),
        ("set_severity", _) => {
            set_severity(&mut transaction, &access, &change.ids, change.severity).await?;
        }
        (action @ ("add_tag" | "remove_tag"), _) => {
            let tag = check_tag(change.tag.as_deref().unwrap_or_default())?;
            let tag = (tag, action == "remove_tag");
            set_tag(&mut transaction, &access, &change.ids, tag).await?;
        }
        ("assign", _) => {
            set_assignee(&mut transaction, &access, &change.ids, assignee).await?;
        }
        _ => {
            let detail = "Use `set_status`, `set_severity`, `assign`, `add_tag` or `remove_tag`.";
            return Err(ApiError::invalid("action", detail));
        }
    }
    transaction.commit().await?;
    Ok(Json(Success { success: true }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct FrameRequest {
    /// `raw_id` of frames of an event.
    raw_ids: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct StoredFrame {
    raw_id: String,
    /// The frame as it is in the event.
    #[schema(value_type = Object)]
    contents: Value,
    /// Lines of code: `before`, `line` and `after`.
    #[schema(value_type = Option<Object>)]
    context: Option<Value>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FrameList {
    results: Vec<StoredFrame>,
}

/// Gives the code around frames. Unknown ones are left out.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/stack_frames/batch_get",
    operation_id = "getErrorFrames", tag = "error_tracking",
    params(("team_id" = i64, Path)), request_body = FrameRequest,
    responses((status = 200, body = FrameList), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn frames(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Body<FrameRequest>,
) -> Result<(StatusCode, Json<FrameList>), ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    let mut ids = read_body(body)?.raw_ids;
    ids.retain(|id| !id.contains('\0'));
    if ids.len() > MAX_ISSUES {
        let detail = format!("At most {MAX_ISSUES} frames.");
        return Err(ApiError::invalid("raw_ids", detail));
    }
    let results = sqlx::query_as(
        "SELECT raw_id, contents, context FROM error_frames \
         WHERE team_id = $1 AND raw_id = ANY($2)",
    )
    .bind(team)
    .bind(ids)
    .fetch_all(&context.postgres)
    .await?;
    Ok((StatusCode::OK, Json(FrameList { results })))
}
