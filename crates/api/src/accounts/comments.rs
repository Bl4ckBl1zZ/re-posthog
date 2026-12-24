//! Discussions: comments on an insight, a flag, a recording and so on, with answers,
//! tasks, reactions and mails to those who are mentioned.
//!
//! The things themselves belong to other modules, which this one does not ask: a comment on
//! something that is not there is a row that nobody sees. The rights are those of the
//! project, and only the author changes or deletes a comment.

use std::sync::Arc;

use app_core::auth::{Level, Scope};
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, PgExecutor, Postgres, Transaction};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::Accounts;
use super::access::Reach;
use super::change::Hold;
use super::http::{Body, Ids, Params, Service};
use super::organizations::UserBasic;

const MAX_CONTENT: usize = 10_000;
const MAX_MENTIONS: usize = 20;
/// Different ones by one person on one comment.
const MAX_REACTIONS: i64 = 20;

#[derive(Serialize, Deserialize, ToSchema)]
pub struct Reaction {
    emoji: String,
    users: Vec<UserBasic>,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Comment {
    id: Uuid,
    /// Kind of the thing, such as `Insight`.
    scope: String,
    item_id: String,
    /// The moment in a recording that it is about.
    item_time: Option<DateTime<Utc>>,
    content: String,
    /// The first comment of the thread that this one answers.
    source_comment: Option<Uuid>,
    is_task: bool,
    completed_at: Option<DateTime<Utc>>,
    #[sqlx(json(nullable))]
    completed_by: Option<UserBasic>,
    /// Null if the person has left the organisation.
    #[sqlx(json(nullable))]
    created_by: Option<UserBasic>,
    created_at: DateTime<Utc>,
    /// Above 0 once the text was changed.
    version: i32,
    #[sqlx(json)]
    mentions: Vec<UserBasic>,
    #[sqlx(json)]
    reactions: Vec<Reaction>,
}

/// `$1` is the organisation. People who have left it are not named.
macro_rules! comments {
    ($rest:literal) => {
        concat!(
            "SELECT c.id, c.scope, c.item_id, c.item_time, c.content, c.source_comment,
                 c.is_task, c.completed_at, c.created_at, c.version,
                 (SELECT jsonb_build_object('uuid', u.uuid, 'name', u.name, 'email', u.email,
                      'picture', u.picture)
                  FROM users u JOIN organization_members m ON m.user_id = u.id
                  WHERE u.id = c.created_by AND m.organization_id = $1) AS created_by,
                 (SELECT jsonb_build_object('uuid', u.uuid, 'name', u.name, 'email', u.email,
                      'picture', u.picture)
                  FROM users u JOIN organization_members m ON m.user_id = u.id
                  WHERE u.id = c.completed_by AND m.organization_id = $1) AS completed_by,
                 coalesce((SELECT jsonb_agg(jsonb_build_object('uuid', u.uuid, 'name', u.name,
                      'email', u.email, 'picture', u.picture) ORDER BY u.name, u.id)
                  FROM users u JOIN organization_members m ON m.user_id = u.id
                  WHERE u.id = ANY(c.mentions) AND m.organization_id = $1), '[]') AS mentions,
                 coalesce((SELECT jsonb_agg(jsonb_build_object('emoji', r.emoji,
                      'users', r.users) ORDER BY r.first, r.emoji)
                  FROM (SELECT r.emoji, min(r.created_at) AS first,
                            jsonb_agg(jsonb_build_object('uuid', u.uuid, 'name', u.name,
                                'email', u.email, 'picture', u.picture)
                                ORDER BY r.created_at, u.id) AS users
                        FROM comment_reactions r JOIN users u ON u.id = r.user_id
                        JOIN organization_members m ON m.user_id = u.id
                        WHERE r.comment_id = c.id AND m.organization_id = $1
                        GROUP BY r.emoji) r), '[]') AS reactions
             FROM comments c WHERE c.deleted_at IS NULL ",
            $rest
        )
    };
}

/// The first comments of threads, with the numbers of the parameters for the teams, the kind,
/// the thing, the comment itself and the text. What is null does not count.
macro_rules! threads {
    ($what:literal, $rest:literal, $teams:literal, $scope:literal, $item:literal, $id:literal,
        $text:literal) => {
        concat!(
            $what,
            " FROM comments t WHERE t.team_id = ANY($",
            $teams,
            ") AND ($",
            $scope,
            "::text IS NULL OR t.scope = $",
            $scope,
            ") AND ($",
            $item,
            "::text IS NULL OR t.item_id = $",
            $item,
            ") AND ($",
            $id,
            "::uuid IS NULL OR t.id = $",
            $id,
            ") AND ($",
            $text,
            "::text IS NULL OR EXISTS (SELECT FROM comments o
                 WHERE coalesce(o.source_comment, o.id) = t.id AND o.deleted_at IS NULL
                     AND strpos(lower(o.content), lower($",
            $text,
            ")) > 0)) AND t.source_comment IS NULL AND t.deleted_at IS NULL ",
            $rest
        )
    };
}

async fn one(
    db: impl PgExecutor<'_>,
    organization: Uuid,
    id: Uuid,
) -> Result<Json<Comment>, ApiError> {
    let comment = sqlx::query_as(comments!("AND c.id = $2"));
    let comment = comment.bind(organization).bind(id).fetch_optional(db);
    comment.await?.map(Json).ok_or(ApiError::NotFound)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct About {
    /// Kind of the thing, such as `Insight`. Without it, all kinds count.
    scope: Option<String>,
    item_id: Option<String>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Listing {
    /// Kind of the thing, such as `Insight`. Without it, those of all kinds.
    scope: Option<String>,
    item_id: Option<String>,
    /// Only the thread that starts with this comment.
    source_comment: Option<Uuid>,
    /// Only threads with a comment that has this text.
    search: Option<String>,
    /// How many threads, the newest ones. Default 50, at most 500.
    limit: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct CommentList {
    /// Oldest thread first, and its answers right behind it.
    results: Vec<Comment>,
    /// Threads that are older than these.
    older: i64,
}

/// What people wrote, about one thing or about all, in all environments of the project.
#[utoipa::path(get, path = "/api/projects/{team_id}/comments/", operation_id = "listComments",
    tag = "comments",
    params(("team_id" = String, Path, description = "Id, or `@current`"), Listing),
    responses((status = 200, body = CommentList), (status = "4XX", body = ErrorBody)))]
pub async fn list(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Params(listing): Params<Listing>,
) -> Result<Json<CommentList>, ApiError> {
    let scope = Scope::read("comment");
    let access = accounts.environment_access(&headers, &id, scope, Level::Member);
    let (_, reach) = access.await?;
    let limit = listing.limit.unwrap_or(50).clamp(1, 500);
    let teams = reach.reachable_teams();
    if listing
        .search
        .as_deref()
        .is_some_and(|text| text.contains('\0'))
    {
        return Err(ApiError::invalid("search", "This has invalid text."));
    }
    let all: i64 = sqlx::query_scalar(threads!("SELECT count(*)", "", 1, 2, 3, 4, 5))
        .bind(&teams)
        .bind(&listing.scope)
        .bind(&listing.item_id)
        .bind(listing.source_comment)
        .bind(&listing.search)
        .fetch_one(&accounts.pool)
        .await?;
    const PAGE: &str = concat!(
        comments!("AND coalesce(c.source_comment, c.id) IN ("),
        threads!(
            "SELECT t.id",
            "ORDER BY t.created_at DESC, t.id DESC LIMIT $7",
            2,
            3,
            4,
            5,
            6
        ),
        ") ORDER BY (SELECT t.created_at FROM comments t
                 WHERE t.id = coalesce(c.source_comment, c.id)),
             coalesce(c.source_comment, c.id), c.source_comment IS NOT NULL, c.created_at, c.id"
    );
    let results: Vec<Comment> = sqlx::query_as(PAGE)
        .bind(reach.organization_id)
        .bind(&teams)
        .bind(&listing.scope)
        .bind(&listing.item_id)
        .bind(listing.source_comment)
        .bind(&listing.search)
        .bind(limit)
        .fetch_all(&accounts.pool)
        .await?;
    Ok(Json(CommentList {
        results,
        older: (all - limit).max(0),
    }))
}

#[derive(Serialize, ToSchema)]
pub struct CommentCount {
    /// Answers count too, tasks that are done do not.
    count: i64,
}

#[utoipa::path(get, path = "/api/projects/{team_id}/comments/count/",
    operation_id = "countComments", tag = "comments",
    params(("team_id" = String, Path, description = "Id, or `@current`"), About),
    responses((status = 200, body = CommentCount), (status = "4XX", body = ErrorBody)))]
pub async fn count(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Params(about): Params<About>,
) -> Result<Json<CommentCount>, ApiError> {
    let scope = Scope::read("comment");
    let access = accounts.environment_access(&headers, &id, scope, Level::Member);
    let (_, reach) = access.await?;
    let count = sqlx::query_scalar(
        "SELECT count(*) FROM comments c LEFT JOIN comments t ON t.id = c.source_comment
         WHERE c.team_id = ANY($1) AND ($2::text IS NULL OR c.scope = $2)
             AND ($3::text IS NULL OR c.item_id = $3)
             AND c.deleted_at IS NULL AND t.deleted_at IS NULL
             AND NOT (c.is_task AND c.completed_at IS NOT NULL)",
    )
    .bind(reach.reachable_teams())
    .bind(about.scope)
    .bind(about.item_id)
    .fetch_one(&accounts.pool)
    .await?;
    Ok(Json(CommentCount { count }))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Commented {
    /// Kind of the things, such as `Replay`.
    scope: String,
    /// Only with a comment that has this text.
    search: Option<String>,
    /// Default 100, at most 1,000.
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct CommentedItem {
    item_id: String,
    /// Comments and answers, or those with the text that was looked for.
    count: i64,
    last_comment_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct CommentedItems {
    /// The one with the newest comment first.
    results: Vec<CommentedItem>,
    has_more: bool,
}

/// Which things of a kind have comments, such as all recordings with one.
#[utoipa::path(get, path = "/api/projects/{team_id}/comments/items/",
    operation_id = "listCommentedItems", tag = "comments",
    params(("team_id" = String, Path, description = "Id, or `@current`"), Commented),
    responses((status = 200, body = CommentedItems), (status = "4XX", body = ErrorBody)))]
pub async fn items(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Params(commented): Params<Commented>,
) -> Result<Json<CommentedItems>, ApiError> {
    let scope = Scope::read("comment");
    let access = accounts.environment_access(&headers, &id, scope, Level::Member);
    let (_, reach) = access.await?;
    let limit = commented.limit.unwrap_or(100).clamp(1, 1000);
    let mut results: Vec<CommentedItem> = sqlx::query_as(
        "SELECT c.item_id, count(*) AS count, max(c.created_at) AS last_comment_at
         FROM comments c LEFT JOIN comments t ON t.id = c.source_comment
         WHERE c.team_id = ANY($1) AND c.scope = $2
             AND c.deleted_at IS NULL AND t.deleted_at IS NULL
             AND strpos(lower(c.content), lower($3)) > 0
         GROUP BY c.item_id ORDER BY max(c.created_at) DESC, c.item_id LIMIT $4 OFFSET $5",
    )
    .bind(reach.reachable_teams())
    .bind(commented.scope)
    // Every text has an empty one at its start.
    .bind(commented.search.unwrap_or_default())
    .bind(limit + 1)
    .bind(commented.offset.unwrap_or(0).max(0))
    .fetch_all(&accounts.pool)
    .await?;
    let has_more = results.len() as i64 > limit;
    results.truncate(limit as usize);
    Ok(Json(CommentedItems { results, has_more }))
}

fn check_content(content: &str) -> Result<String, ApiError> {
    let content = content.trim();
    let problem = if content.is_empty() {
        "Write something first."
    } else if content.chars().count() > MAX_CONTENT {
        "Use at most 10,000 characters."
    } else if content.contains('\0') {
        "This has invalid text."
    } else {
        return Ok(content.to_owned());
    };
    Err(ApiError::invalid("content", problem))
}

/// Somebody who is mentioned, and can open the project.
#[derive(sqlx::FromRow)]
struct Mentioned {
    id: i64,
    email: String,
    wants_mail: bool,
}

/// All of them have to have access, so that nobody waits for an answer of someone who
/// never sees the question.
async fn mentioned(
    db: &mut PgConnection,
    reach: &Reach,
    mut uuids: Vec<Uuid>,
) -> Result<Vec<Mentioned>, ApiError> {
    uuids.sort_unstable();
    uuids.dedup();
    if uuids.len() > MAX_MENTIONS {
        let detail = format!("Mention at most {MAX_MENTIONS} people.");
        return Err(ApiError::invalid("mentions", detail));
    }
    let found: Vec<Mentioned> = sqlx::query_as(
        "SELECT u.id, u.email, u.email_verified_at IS NOT NULL
                 AND coalesce(u.settings #>> '{notifications,mentions}', 'true') <> 'false'
                 AS wants_mail
         FROM organization_members m
         JOIN users u ON u.id = m.user_id
         JOIN organizations o ON o.id = m.organization_id
         JOIN projects p ON p.organization_id = o.id
         WHERE p.id = $1 AND o.id = $2 AND u.uuid = ANY($3) AND u.is_active
             AND address_allowed(u.email, o.allowed_domains)
             AND (m.level >= 8 OR NOT p.is_private OR EXISTS (
                 SELECT 1 FROM project_members pm
                 WHERE pm.project_id = p.id AND pm.user_id = u.id))
         ORDER BY u.id",
    )
    .bind(reach.project_id)
    .bind(reach.organization_id)
    .bind(&uuids)
    .fetch_all(db)
    .await?;
    if found.len() < uuids.len() {
        let detail = "Somebody whom you mention cannot open this project.";
        return Err(ApiError::invalid("mentions", detail));
    }
    Ok(found)
}

/// Where the web app shows the thing, below the environment. Kinds without a page of their
/// own lead to the start page.
fn page_of(scope: &str, item: &str) -> String {
    let is_plain = |byte: &u8| byte.is_ascii_alphanumeric() || b"-._~".contains(byte);
    let item: String = item
        .bytes()
        .map(|byte| match is_plain(&byte) {
            true => char::from(byte).to_string(),
            false => format!("%{byte:02X}"),
        })
        .collect();
    let path = match scope {
        "Action" => "actions",
        "BatchExport" => "batch_exports",
        "Cohort" => "cohorts",
        "Dashboard" => "dashboard",
        "ErrorTrackingIssue" => "error_tracking",
        "Experiment" => "experiments",
        "FeatureFlag" => "feature_flags",
        "HogFunction" => "destinations",
        "Insight" => "insights",
        "Person" => "persons",
        "Replay" => "replay",
        "SessionRecordingPlaylist" => "replay/playlists",
        "Survey" => "surveys",
        _ => return String::new(),
    };
    format!("/{path}/{item}")
}

/// What a mail to those who were mentioned says.
struct Notice {
    to: Vec<Mentioned>,
    team: i64,
    comment: Uuid,
    scope: String,
    item: String,
    content: String,
}

impl Accounts {
    /// Sends the mails in the background: the comment is stored in any case.
    async fn tell(self: &Arc<Self>, by: i64, notice: Notice) -> Result<(), ApiError> {
        let to: Vec<String> = notice
            .to
            .into_iter()
            .filter(|person| person.wants_mail && person.id != by)
            .map(|person| person.email)
            // Beyond the limit of mails the comment itself has to be enough.
            .take_while(|_| self.limits.mail.check(by).is_ok())
            .collect();
        if to.is_empty() || self.mailer.is_none() {
            return Ok(());
        }
        let author = "SELECT coalesce(nullif(name, ''), email) FROM users WHERE id = $1";
        let author: String = sqlx::query_scalar(author)
            .bind(by)
            .fetch_one(&self.pool)
            .await?;
        let (site, team, id) = (&self.site, notice.team, notice.comment);
        let page = page_of(&notice.scope, &notice.item);
        let subject = format!("{author} mentioned you in a comment");
        let text = format!(
            "{author} mentioned you in a comment:\n\n{}\n\n\
             Open it to answer:\n{site}/project/{team}{page}#panel=discussion:{id}\n\n\
             You can turn these mails off in the settings of your account:\n\
             {site}/project/{team}/settings/notifications\n",
            notice.content
        );
        let accounts = self.clone();
        tokio::spawn(async move {
            for to in to {
                if let Err(error) = accounts.mail(to, &subject, text.clone()).await {
                    tracing::error!(%error, "a mail about a comment was not sent");
                }
            }
        });
        Ok(())
    }

    /// The transaction for a change of one comment, which the caller can see. `own`: only
    /// the author may.
    async fn change_comment(
        &self,
        headers: &HeaderMap,
        team: &str,
        id: Uuid,
        own: bool,
    ) -> Result<(Transaction<'static, Postgres>, Reach, Found), ApiError> {
        let scope = Scope::write("comment");
        let access = self.environment_access(headers, team, scope, Level::Member);
        let (_, reach) = access.await?;
        let (mut db, reach) = self.change_project(reach, Hold::Shared).await?;
        let found: Option<Found> = sqlx::query_as(
            "SELECT c.team_id, c.scope, c.item_id, c.created_by, c.mentions,
                 c.deleted_at IS NOT NULL AS is_deleted
             FROM comments c WHERE c.id = $1 AND c.team_id = ANY($2) FOR UPDATE",
        )
        .bind(id)
        .bind(reach.reachable_teams())
        .fetch_optional(&mut *db)
        .await?;
        let found = found.ok_or(ApiError::NotFound)?;
        let is_author = found.created_by == Some(reach.caller.user_id);
        // Only the author can bring it back, so to all others it is gone.
        if found.is_deleted && !(own && is_author) {
            return Err(ApiError::NotFound);
        }
        if own && !is_author {
            return Err(ApiError::Refused("Only its author can change a comment."));
        }
        Ok((db, reach, found))
    }
}

#[derive(sqlx::FromRow)]
struct Found {
    team_id: i64,
    scope: String,
    item_id: String,
    created_by: Option<i64>,
    mentions: Vec<i64>,
    is_deleted: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct CreateComment {
    /// Kind of the thing, with the names of the activity log, such as `Insight`.
    scope: String,
    item_id: String,
    /// The moment in a recording that it is about.
    #[serde(default)]
    item_time: Option<DateTime<Utc>>,
    content: String,
    /// Uuids of members, who get a mail.
    #[serde(default)]
    mentions: Vec<Uuid>,
    /// The comment that this one answers.
    #[serde(default)]
    source_comment: Option<Uuid>,
    /// To be ticked off.
    #[serde(default)]
    is_task: bool,
}

#[utoipa::path(post, path = "/api/projects/{team_id}/comments/", operation_id = "createComment",
    tag = "comments", params(("team_id" = String, Path, description = "Id, or `@current`")),
    request_body = CreateComment,
    responses((status = 201, body = Comment), (status = "4XX", body = ErrorBody)))]
pub async fn create(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<CreateComment>,
) -> Result<(StatusCode, Json<Comment>), ApiError> {
    let scope = Scope::write("comment");
    let access = accounts.environment_access(&headers, &id, scope, Level::Member);
    let (team, reach) = access.await?;
    let content = check_content(&input.content)?;
    let is_kind = |c: char| c.is_ascii_alphanumeric();
    if input.scope.is_empty() || input.scope.len() > 60 || !input.scope.chars().all(is_kind) {
        return Err(ApiError::invalid("scope", "This is not a kind of thing."));
    }
    let length = input.item_id.chars().count();
    if !(1..=400).contains(&length) || input.item_id.chars().any(char::is_control) {
        return Err(ApiError::invalid("item_id", "This is not an id."));
    }
    let (mut db, reach) = accounts.change_project(reach, Hold::Shared).await?;
    // An answer to an answer belongs to the same thread.
    let thread: Option<Uuid> = match input.source_comment {
        None => None,
        Some(source) => {
            let thread = sqlx::query_scalar(
                "SELECT t.id FROM comments c
                 JOIN comments t ON t.id = coalesce(c.source_comment, c.id)
                 WHERE c.id = $1 AND c.team_id = ANY($2) AND c.scope = $3 AND c.item_id = $4
                     AND c.deleted_at IS NULL AND t.deleted_at IS NULL",
            )
            .bind(source)
            .bind(reach.reachable_teams())
            .bind(&input.scope)
            .bind(&input.item_id)
            .fetch_optional(&mut *db)
            .await?;
            let gone = || ApiError::invalid("source_comment", "This comment is gone.");
            Some(thread.ok_or_else(gone)?)
        }
    };
    let people = mentioned(&mut db, &reach, input.mentions).await?;
    let by = reach.caller.user_id;
    let new: Uuid = sqlx::query_scalar(
        "INSERT INTO comments (team_id, scope, item_id, content, source_comment, is_task,
             created_by, mentions, item_time)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(team)
    .bind(&input.scope)
    .bind(&input.item_id)
    .bind(&content)
    .bind(thread)
    .bind(input.is_task)
    .bind(by)
    .bind(people.iter().map(|person| person.id).collect::<Vec<_>>())
    .bind(input.item_time)
    .fetch_one(&mut *db)
    .await?;
    let detail = json!({ "comment": new });
    let (kind, item) = (input.scope.as_str(), input.item_id.as_str());
    let entry = reach.record(&mut db, Some(team), kind, item, "commented", detail);
    entry.await?;
    let comment = one(&mut *db, reach.organization_id, new).await?;
    db.commit().await?;
    let notice = Notice {
        to: people,
        team,
        comment: new,
        scope: input.scope,
        item: input.item_id,
        content,
    };
    accounts.tell(by, notice).await?;
    Ok((StatusCode::CREATED, comment))
}

#[utoipa::path(get, path = "/api/projects/{team_id}/comments/{id}/",
    operation_id = "getComment", tag = "comments",
    params(("team_id" = String, Path, description = "Id, or `@current`"), ("id" = Uuid, Path)),
    responses((status = 200, body = Comment), (status = "4XX", body = ErrorBody)))]
pub async fn read(
    Service(accounts): Service,
    Ids((team, id)): Ids<(String, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<Comment>, ApiError> {
    let scope = Scope::read("comment");
    let access = accounts.environment_access(&headers, &team, scope, Level::Member);
    let (_, reach) = access.await?;
    let is_here = "SELECT EXISTS (SELECT FROM comments WHERE id = $1 AND team_id = ANY($2))";
    let is_here = sqlx::query_scalar(is_here)
        .bind(id)
        .bind(reach.reachable_teams());
    match is_here.fetch_one(&accounts.pool).await? {
        true => one(&accounts.pool, reach.organization_id, id).await,
        false => Err(ApiError::NotFound),
    }
}

#[derive(Deserialize, ToSchema)]
pub struct UpdateComment {
    content: Option<String>,
    /// All of them. Only those who were not mentioned before get a mail.
    mentions: Option<Vec<Uuid>>,
    /// True deletes it, false brings it back.
    deleted: Option<bool>,
}

/// Changes only what is sent. Only the author may.
#[utoipa::path(patch, path = "/api/projects/{team_id}/comments/{id}/",
    operation_id = "updateComment", tag = "comments",
    params(("team_id" = String, Path, description = "Id, or `@current`"), ("id" = Uuid, Path)),
    request_body = UpdateComment,
    responses((status = 200, body = Comment, description = "As it was, if it is deleted now"),
        (status = "4XX", body = ErrorBody)))]
pub async fn update(
    Service(accounts): Service,
    Ids((team, id)): Ids<(String, Uuid)>,
    headers: HeaderMap,
    Body(input): Body<UpdateComment>,
) -> Result<Json<Comment>, ApiError> {
    let (mut db, reach, found) = accounts.change_comment(&headers, &team, id, true).await?;
    let content = input.content.as_deref().map(check_content).transpose()?;
    if found.is_deleted && input.deleted != Some(false) {
        return Err(ApiError::NotFound);
    }
    let people = match input.mentions {
        Some(uuids) => Some(mentioned(&mut db, &reach, uuids).await?),
        None => None,
    };
    let ids = |people: &Vec<Mentioned>| people.iter().map(|one| one.id).collect::<Vec<_>>();
    sqlx::query(
        "UPDATE comments SET version = version + ($2 IS DISTINCT FROM content
                 AND $2 IS NOT NULL)::integer,
             content = coalesce($2, content), mentions = coalesce($3, mentions),
             deleted_at = NULL
         WHERE id = $1",
    )
    .bind(id)
    .bind(&content)
    .bind(people.as_ref().map(ids))
    .execute(&mut *db)
    .await?;
    // Read before it is marked, since what is deleted cannot be read.
    let comment = one(&mut *db, reach.organization_id, id).await?;
    if input.deleted == Some(true) {
        sqlx::query("UPDATE comments SET deleted_at = now() WHERE id = $1")
            .bind(id)
            .execute(&mut *db)
            .await?;
    }
    db.commit().await?;
    if input.deleted != Some(true)
        && let (Some(mut people), Some(content)) = (people, content)
    {
        people.retain(|person| !found.mentions.contains(&person.id));
        let notice = Notice {
            to: people,
            team: found.team_id,
            comment: id,
            scope: found.scope,
            item: found.item_id,
            content,
        };
        accounts.tell(reach.caller.user_id, notice).await?;
    }
    Ok(comment)
}

/// Ticks a task off. Everyone who can comment may.
#[utoipa::path(post, path = "/api/projects/{team_id}/comments/{id}/complete/",
    operation_id = "completeComment", tag = "comments",
    params(("team_id" = String, Path, description = "Id, or `@current`"), ("id" = Uuid, Path)),
    responses((status = 200, body = Comment), (status = "4XX", body = ErrorBody)))]
pub async fn complete(
    service: Service,
    ids: Ids<(String, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<Comment>, ApiError> {
    set_done(service, ids, headers, true).await
}

/// Makes a task open again.
#[utoipa::path(post, path = "/api/projects/{team_id}/comments/{id}/reopen/",
    operation_id = "reopenComment", tag = "comments",
    params(("team_id" = String, Path, description = "Id, or `@current`"), ("id" = Uuid, Path)),
    responses((status = 200, body = Comment), (status = "4XX", body = ErrorBody)))]
pub async fn reopen(
    service: Service,
    ids: Ids<(String, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<Comment>, ApiError> {
    set_done(service, ids, headers, false).await
}

async fn set_done(
    Service(accounts): Service,
    Ids((team, id)): Ids<(String, Uuid)>,
    headers: HeaderMap,
    done: bool,
) -> Result<Json<Comment>, ApiError> {
    let (mut db, reach, _) = accounts.change_comment(&headers, &team, id, false).await?;
    // Who was first stays.
    let updated = sqlx::query(
        "UPDATE comments SET
             completed_by = CASE WHEN NOT $2 THEN NULL
                 WHEN completed_at IS NULL THEN $3 ELSE completed_by END,
             completed_at = CASE WHEN $2 THEN coalesce(completed_at, now()) END
         WHERE id = $1 AND is_task",
    )
    .bind(id)
    .bind(done)
    .bind(reach.caller.user_id)
    .execute(&mut *db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::Conflict("This comment is not a task.".into()));
    }
    let comment = one(&mut *db, reach.organization_id, id).await?;
    db.commit().await?;
    Ok(comment)
}

#[derive(Deserialize, ToSchema)]
pub struct React {
    emoji: String,
    /// False takes it back.
    on: bool,
}

/// Adds or removes a reaction of the caller.
#[utoipa::path(post, path = "/api/projects/{team_id}/comments/{id}/reactions/",
    operation_id = "reactToComment", tag = "comments",
    params(("team_id" = String, Path, description = "Id, or `@current`"), ("id" = Uuid, Path)),
    request_body = React,
    responses((status = 200, body = Comment), (status = "4XX", body = ErrorBody)))]
pub async fn react(
    Service(accounts): Service,
    Ids((team, id)): Ids<(String, Uuid)>,
    headers: HeaderMap,
    Body(input): Body<React>,
) -> Result<Json<Comment>, ApiError> {
    let (mut db, reach, _) = accounts.change_comment(&headers, &team, id, false).await?;
    // No list of all emoji is needed: one symbol, which may be made of several.
    let is_emoji = !input.emoji.is_empty()
        && input.emoji.len() <= 40
        && !input.emoji.is_ascii()
        && !input
            .emoji
            .chars()
            .any(|c| c.is_control() || c.is_alphanumeric());
    if !is_emoji {
        return Err(ApiError::invalid("emoji", "This is not an emoji."));
    }
    let user = reach.caller.user_id;
    if input.on {
        sqlx::query(
            "INSERT INTO comment_reactions (comment_id, user_id, emoji) SELECT $1, $2, $3
             WHERE (SELECT count(*) FROM comment_reactions
                 WHERE comment_id = $1 AND user_id = $2) < $4
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(user)
        .bind(&input.emoji)
        .bind(MAX_REACTIONS)
        .execute(&mut *db)
        .await?;
    } else {
        sqlx::query(
            "DELETE FROM comment_reactions
             WHERE comment_id = $1 AND user_id = $2 AND emoji = $3",
        )
        .bind(id)
        .bind(user)
        .bind(&input.emoji)
        .execute(&mut *db)
        .await?;
    }
    let comment = one(&mut *db, reach.organization_id, id).await?;
    db.commit().await?;
    Ok(comment)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_lead_to_the_page_of_the_thing() {
        assert_eq!(page_of("Insight", "aBc123"), "/insights/aBc123");
        assert_eq!(
            page_of("SessionRecordingPlaylist", "7"),
            "/replay/playlists/7"
        );
        assert_eq!(
            page_of("Person", "a/../b?c#d ü"),
            "/persons/a%2F..%2Fb%3Fc%23d%20%C3%BC"
        );
        assert_eq!(page_of("Something", "1"), "");
    }

    #[test]
    fn content_is_checked() {
        assert_eq!(check_content("  a\nb ").unwrap(), "a\nb");
        for bad in ["", " \n", "a\0b", &"x".repeat(MAX_CONTENT + 1)] {
            assert!(check_content(bad).is_err());
        }
    }
}
