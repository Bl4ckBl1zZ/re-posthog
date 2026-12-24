//! What each person keeps in the sidebar: the things they have starred, in their own order,
//! and those that they have opened last.

use std::collections::{HashMap, HashSet};

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::UserId;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::folders;
use crate::http::{Access, Body, Params, access, add};
use crate::search::ENTITIES;

const TAG: &str = "sidebar";
// They belong to the person, and say no more than the names of things.
const READ: Scope = Scope::read("project");
const WRITE: Scope = Scope::write("project");
const MOST_STARRED: i64 = 500;
/// As in PostHog.
const RECENT: i64 = 15;
/// More than are shown, since some can be deleted.
const RECENT_KEPT: i64 = 50;

pub fn routes() -> OpenApiRouter<Context> {
    let router = add(OpenApiRouter::new(), routes!(starred, star, order));
    let router = add(router, routes!(unstar));
    add(router, routes!(recent, open))
}

fn person(access: &Access) -> Result<UserId, ApiError> {
    access.user.ok_or(ApiError::Forbidden)
}

/// Something as it is kept: `type`, `ref`, `name` and `href`.
struct Thing {
    kind: String,
    id: String,
    name: String,
    href: String,
}

impl Thing {
    fn read(body: &Body) -> Result<Self, ApiError> {
        let text = |key: &str, max: usize| {
            let text = body.text(key, max)?.unwrap_or_default();
            Ok::<_, ApiError>(text.trim().to_owned())
        };
        let thing = Self {
            kind: text("type", 100)?,
            id: text("ref", 1000)?,
            name: text("name", 400)?,
            href: text("href", 2000)?,
        };
        for (key, value) in [("type", &thing.kind), ("ref", &thing.id)] {
            if value.is_empty() {
                return Err(ApiError::invalid(key, "This field may not be blank."));
            }
        }
        // The app puts the project before it, so nothing leads out of it.
        if thing.href.starts_with('/') || thing.href.contains("://") {
            return Err(ApiError::invalid("href", "A path below the project."));
        }
        Ok(thing)
    }
}

/// What a key needs to see the name of something of this kind, as names can be addresses of
/// people. `None`: `project` is enough, which every request here has.
fn scope_of(kind: &str) -> Option<&'static str> {
    if let Some(entity) = ENTITIES.iter().find(|entity| entity.name == kind) {
        return Some(entity.scope);
    }
    match kind {
        "page" | "folder" => None,
        "person" => Some("person"),
        "group" => Some("group"),
        "session_recording" => Some("session_recording"),
        // Sessions, and what a later version of the app adds.
        _ => Some("query"),
    }
}

/// Those of these kinds that the caller may see. People who are signed in see all.
async fn visible<'a>(
    context: &Context,
    headers: &HeaderMap,
    access: &Access,
    kinds: impl Iterator<Item = &'a str>,
) -> Result<HashSet<String>, ApiError> {
    let kinds: HashSet<&str> = kinds.collect();
    let mut may = HashSet::new();
    for kind in kinds {
        let is_visible = match scope_of(kind) {
            None => true,
            Some(object) => {
                let answer = context
                    .auth
                    .team(headers, access.team.id, Scope::read(object));
                match answer.await {
                    Ok(_) => true,
                    Err(ApiError::Forbidden) => false,
                    Err(error) => return Err(error),
                }
            }
        };
        if is_visible {
            may.insert(kind.to_owned());
        }
    }
    Ok(may)
}

/// The names that objects have now, by their kind and what they are kept by.
async fn names(
    context: &Context,
    access: &Access,
    kept: &[(String, String)],
) -> Result<HashMap<(String, String), String>, ApiError> {
    let mut names = HashMap::new();
    for entity in &ENTITIES {
        let ids = kept.iter().filter(|(kind, _)| kind == entity.name);
        let ids: Vec<&str> = ids.map(|(_, id)| id.as_str()).collect();
        if ids.is_empty() {
            continue;
        }
        let sql = format!(
            "SELECT given.id, coalesce(nullif(item.title, ''), 'Untitled')
             FROM unnest($4::text[]) given (id)
             JOIN {} item ON item.ref = given.id OR item.number = given.id",
            entity.items()
        );
        let rows: Vec<(String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(access.owner)
            .bind(access.team.id)
            .bind(access.team.project_id)
            .bind(ids)
            .fetch_all(&context.postgres)
            .await?;
        for (id, name) in rows {
            names.insert((entity.name.to_owned(), id), name);
        }
    }
    Ok(names)
}

fn is_object(kind: &str) -> bool {
    ENTITIES.iter().any(|entity| entity.name == kind)
}

/// What somebody has starred, in their order. Things that do not exist any more are left out.
#[utoipa::path(get, path = "/api/projects/{team_id}/starred/", operation_id = "listStarred",
    tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn starred(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let mut rows: Vec<(i64, String, String, String, String)> = sqlx::query_as(
        "SELECT id, type, ref, name, href FROM starred_items
         WHERE team_id = $1 AND user_id = $2 ORDER BY position, id",
    )
    .bind(access.team.id)
    .bind(person(&access)?)
    .fetch_all(&context.postgres)
    .await?;
    let kinds = rows.iter().map(|(_, kind, ..)| kind.as_str());
    let may = visible(&context, &headers, &access, kinds).await?;
    rows.retain(|(_, kind, ..)| may.contains(kind));
    let kept: Vec<_> = { rows.iter() }
        .map(|(_, kind, id, ..)| (kind.clone(), id.clone()))
        .collect();
    let mut names = names(&context, &access, &kept).await?;
    let folders = match kept.iter().any(|(kind, _)| kind == "folder") {
        true => folders::paths(&context, &access).await?,
        false => Default::default(),
    };
    let results = rows.into_iter().filter_map(|(id, kind, item, name, href)| {
        let name = match kind.as_str() {
            "folder" if !folders.contains(&item) => return None,
            kind if is_object(kind) => names.remove(&(kind.to_owned(), item.clone()))?,
            _ => name,
        };
        Some(json!({"id": id, "type": kind, "ref": item, "name": name, "href": href}))
    });
    let results: Vec<Value> = results.collect();
    Ok(Json(json!({"results": results})))
}

/// Stars something: `type`, `ref`, `name` and `href`, its path below the project. It comes last.
#[utoipa::path(post, path = "/api/projects/{team_id}/starred/", operation_id = "addStarred",
    tag = TAG, params(("team_id" = i64, Path)), request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody)))]
async fn star(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let user = person(&access)?;
    let thing = Thing::read(&body)?;
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO starred_items (team_id, user_id, type, ref, name, href, position)
         SELECT $1, $2, $3, $4, $5, $6, coalesce(max(position), 0) + 1
         FROM starred_items WHERE team_id = $1 AND user_id = $2 HAVING count(*) < $7
         ON CONFLICT (team_id, user_id, type, ref)
             DO UPDATE SET name = excluded.name, href = excluded.href
         RETURNING id",
    )
    .bind(access.team.id)
    .bind(user)
    .bind(&thing.kind)
    .bind(&thing.id)
    .bind(&thing.name)
    .bind(&thing.href)
    .bind(MOST_STARRED)
    .fetch_optional(&context.postgres)
    .await?;
    let id = id.ok_or_else(|| {
        let detail = format!("No more than {MOST_STARRED} things can be starred.");
        ApiError::invalid("ref", detail)
    })?;
    let Thing {
        kind,
        id: item,
        name,
        href,
    } = thing;
    let made = json!({"id": id, "type": kind, "ref": item, "name": name, "href": href});
    Ok((StatusCode::CREATED, Json(made)))
}

/// Changes the order: all ids in `order`. Those that are not in it come last.
#[utoipa::path(patch, path = "/api/projects/{team_id}/starred/", operation_id = "orderStarred",
    tag = TAG, params(("team_id" = i64, Path)), request_body = Object,
    responses((status = 204), (status = 400, body = ErrorBody)))]
async fn order(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let ids = body.ids("order")?;
    let ids = ids.ok_or_else(|| ApiError::invalid("order", "This field is required."))?;
    sqlx::query(
        "UPDATE starred_items SET position = coalesce(array_position($3::bigint[], id), $4)
         WHERE team_id = $1 AND user_id = $2",
    )
    .bind(access.team.id)
    .bind(person(&access)?)
    .bind(&ids)
    .bind(i32::MAX - 1)
    .execute(&context.postgres)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path = "/api/projects/{team_id}/starred/{id}/",
    operation_id = "removeStarred", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
async fn unstar(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let done =
        sqlx::query("DELETE FROM starred_items WHERE id = $1 AND team_id = $2 AND user_id = $3")
            .bind(id)
            .bind(access.team.id)
            .bind(person(&access)?)
            .execute(&context.postgres)
            .await?;
    match done.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

/// What somebody has opened last, the newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/recent/", operation_id = "listRecent",
    tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn recent(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let mut rows: Vec<(String, String, String, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT type, ref, name, href, viewed_at FROM recent_items
         WHERE team_id = $1 AND user_id = $2 ORDER BY viewed_at DESC LIMIT $3",
    )
    .bind(access.team.id)
    .bind(person(&access)?)
    .bind(RECENT_KEPT)
    .fetch_all(&context.postgres)
    .await?;
    let kinds = rows.iter().map(|(kind, ..)| kind.as_str());
    let may = visible(&context, &headers, &access, kinds).await?;
    rows.retain(|(kind, ..)| may.contains(kind));
    let kept: Vec<_> = { rows.iter() }
        .map(|(kind, id, ..)| (kind.clone(), id.clone()))
        .collect();
    let mut names = names(&context, &access, &kept).await?;
    let results = rows.into_iter().filter_map(|(kind, id, name, href, at)| {
        let name = match is_object(&kind) {
            true => names.remove(&(kind.clone(), id.clone()))?,
            false => name,
        };
        Some(json!({"type": kind, "ref": id, "name": name, "href": href, "viewed_at": at}))
    });
    let results: Vec<Value> = results.take(RECENT as usize).collect();
    Ok(Json(json!({"results": results})))
}

/// Notes that somebody has opened something: `type`, `ref`, `name` and `href`.
#[utoipa::path(post, path = "/api/projects/{team_id}/recent/", operation_id = "addRecent",
    tag = TAG, params(("team_id" = i64, Path)), request_body = Object,
    responses((status = 204), (status = 400, body = ErrorBody)))]
async fn open(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let user = person(&access)?;
    let thing = Thing::read(&body)?;
    sqlx::query(
        "INSERT INTO recent_items (team_id, user_id, type, ref, name, href)
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (team_id, user_id, type, ref)
             DO UPDATE SET name = excluded.name, href = excluded.href, viewed_at = now()",
    )
    .bind(access.team.id)
    .bind(user)
    .bind(&thing.kind)
    .bind(&thing.id)
    .bind(&thing.name)
    .bind(&thing.href)
    .execute(&context.postgres)
    .await?;
    // The table stays small without a job.
    sqlx::query(
        "DELETE FROM recent_items WHERE team_id = $1 AND user_id = $2 AND viewed_at < (
             SELECT viewed_at FROM recent_items WHERE team_id = $1 AND user_id = $2
             ORDER BY viewed_at DESC OFFSET $3 LIMIT 1)",
    )
    .bind(access.team.id)
    .bind(user)
    .bind(RECENT_KEPT - 1)
    .execute(&context.postgres)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
