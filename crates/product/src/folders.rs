//! Folders for all that people make in a project, which everybody there shares. A folder is its
//! path, such as `Growth/Launch`. What nobody has moved lies in `Unfiled/` and the name of its
//! kind, so a new object needs no row.

use std::collections::BTreeSet;

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa::IntoParams;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::http::{Access, Body, Params, QueryOf, access, add, contains};
use crate::search::{ENTITIES, Entity, allowed};

const TAG: &str = "folders";
const READ: Scope = Scope::read("project");
const WRITE: Scope = Scope::write("project");
const UNFILED: &str = "Unfiled";
const MOST_FOLDERS: usize = 5000;
const DEEPEST: usize = 20;
/// Bytes of a whole path. Paths are in indexes, and Postgres refuses more than about 2700 there.
const LONGEST: usize = 1000;
/// Of each kind in one answer.
const MOST_ENTRIES: i64 = 500;
const MOST_MOVED: usize = 1000;

pub fn routes() -> OpenApiRouter<Context> {
    let mut router = add(OpenApiRouter::new(), routes!(list, create, rename));
    for endpoints in [
        routes!(delete),
        routes!(entries),
        routes!(place_of),
        routes!(move_things),
        routes!(add_shortcut),
        routes!(delete_shortcut),
    ] {
        router = add(router, endpoints);
    }
    router
}

/// Without empty parts. The outermost place has no name.
fn clean(attr: &str, path: &str) -> Result<String, ApiError> {
    let parts: Vec<&str> = path
        .split('/')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() > DEEPEST {
        let detail = format!("No more than {DEEPEST} folders inside of each other.");
        return Err(ApiError::invalid(attr, detail));
    }
    if parts.iter().any(|part| part.chars().count() > 200) {
        return Err(ApiError::invalid(attr, "This name is too long."));
    }
    let path = parts.join("/");
    if path.len() > LONGEST {
        return Err(ApiError::invalid(
            attr,
            "These names are too long together.",
        ));
    }
    Ok(path)
}

/// The same, for a folder that must have a name.
fn named(body: &Body, attr: &str) -> Result<String, ApiError> {
    let path = clean(attr, &body.text(attr, 5000)?.unwrap_or_default())?;
    if path.is_empty() {
        return Err(ApiError::invalid(attr, "This field may not be blank."));
    }
    Ok(path)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// The path and all above it.
fn with_parents(path: &str) -> impl Iterator<Item = &str> {
    let ends = path.match_indices('/').map(|(end, _)| end);
    ends.chain([path.len()])
        .map(move |end| &path[..end])
        .filter(|path| !path.is_empty())
}

/// Those that are always there.
fn is_fixed(path: &str) -> bool {
    path == UNFILED || ENTITIES.iter().any(|entity| entity.folder == Some(path))
}

/// Every folder that exists.
pub async fn paths(context: &Context, access: &Access) -> Result<BTreeSet<String>, ApiError> {
    let given: Vec<String> = sqlx::query_scalar(
        "SELECT path FROM folders WHERE project_id = $1
         UNION SELECT folder FROM folder_items WHERE project_id = $1
         UNION SELECT folder FROM folder_shortcuts WHERE project_id = $1",
    )
    .bind(access.team.project_id)
    .fetch_all(&context.postgres)
    .await?;
    let fixed = ENTITIES.iter().filter_map(|entity| entity.folder);
    let all = given.iter().map(String::as_str).chain(fixed);
    Ok(all.flat_map(with_parents).map(str::to_owned).collect())
}

/// By name, and those inside of one right after it. What is not in any folder comes last.
fn sorted(paths: BTreeSet<String>) -> Vec<String> {
    let mut paths: Vec<String> = paths.into_iter().collect();
    let key = |path: &String| {
        let parts = path.split('/').map(str::to_lowercase);
        let is_unfiled = path.split('/').next() == Some(UNFILED);
        (is_unfiled, parts.collect::<Vec<_>>(), path.clone())
    };
    paths.sort_by_cached_key(key);
    paths
}

/// The paths of all folders.
#[utoipa::path(get, path = "/api/projects/{team_id}/folders/", operation_id = "listFolders",
    tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let paths = sorted(paths(&context, &access).await?);
    Ok(Json(json!({"results": paths})))
}

async fn insert(db: &mut PgConnection, access: &Access, path: &str) -> Result<(), ApiError> {
    let insert = sqlx::query(
        "INSERT INTO folders (project_id, path, created_by) VALUES ($1, $2, $3)
         ON CONFLICT DO NOTHING",
    );
    let insert = insert.bind(access.team.project_id).bind(path);
    insert.bind(access.user).execute(db).await?;
    Ok(())
}

/// The same for a folder that somebody names while putting something into it.
async fn insert_new(db: &mut PgConnection, access: &Access, path: &str) -> Result<(), ApiError> {
    let is_full: bool = sqlx::query_scalar(
        "SELECT count(*) >= $2 AND NOT coalesce(bool_or(path = $3), false)
         FROM folders WHERE project_id = $1",
    )
    .bind(access.team.project_id)
    .bind(MOST_FOLDERS as i64)
    .bind(path)
    .fetch_one(&mut *db)
    .await?;
    if is_full {
        let detail = format!("No more than {MOST_FOLDERS} folders are possible.");
        return Err(ApiError::invalid("folder", detail));
    }
    insert(db, access, path).await
}

/// Makes the folder `path`, with those above it.
#[utoipa::path(post, path = "/api/projects/{team_id}/folders/", operation_id = "createFolder",
    tag = TAG, params(("team_id" = i64, Path)), request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody)))]
async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let path = named(&body, "path")?;
    let all = paths(&context, &access).await?;
    if all.contains(&path) {
        return Err(ApiError::invalid("path", "This folder exists."));
    }
    if all.len() >= MOST_FOLDERS {
        let detail = format!("No more than {MOST_FOLDERS} folders are possible.");
        return Err(ApiError::invalid("path", detail));
    }
    let mut db = context.postgres.begin().await?;
    insert(&mut db, &access, &path).await?;
    db.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({"path": path}))))
}

/// Gives the folder `path` the path `to`: another name, another place, or both. All that is in it
/// goes with it, also the stars that people have given it.
#[utoipa::path(patch, path = "/api/projects/{team_id}/folders/", operation_id = "renameFolder",
    tag = TAG, params(("team_id" = i64, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody)))]
async fn rename(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let (path, to) = (named(&body, "path")?, named(&body, "to")?);
    let all = paths(&context, &access).await?;
    if !all.contains(&path) {
        return Err(ApiError::NotFound);
    }
    if is_fixed(&path) {
        let detail = "This folder is always there. Move what is in it instead.";
        return Err(ApiError::invalid("path", detail));
    }
    if path == to {
        return Ok(Json(json!({"path": to})));
    }
    if to.starts_with(&format!("{path}/")) {
        let detail = "A folder cannot lie inside of itself.";
        return Err(ApiError::invalid("to", detail));
    }
    if all.contains(&to) {
        return Err(ApiError::invalid("to", "This folder exists."));
    }
    let inside = format!("{path}/");
    let longest = all.iter().filter(|other| other.starts_with(&inside));
    let longest = longest.map(String::len).max().unwrap_or(path.len());
    if longest - path.len() + to.len() > LONGEST {
        let detail = "With this name, the folders inside of it have names that are too long.";
        return Err(ApiError::invalid("to", detail));
    }
    let project = access.team.project_id;
    let mut db = context.postgres.begin().await?;
    for sql in [
        "UPDATE folders SET path = $3 || substr(path, length($2) + 1)
         WHERE project_id = $1 AND (path = $2 OR starts_with(path, $2 || '/'))",
        "UPDATE folder_items SET folder = $3 || substr(folder, length($2) + 1)
         WHERE project_id = $1 AND (folder = $2 OR starts_with(folder, $2 || '/'))",
        "UPDATE folder_shortcuts SET folder = $3 || substr(folder, length($2) + 1)
         WHERE project_id = $1 AND (folder = $2 OR starts_with(folder, $2 || '/'))",
        // The name of a starred folder is its last part. Somebody can have a star left from an
        // older folder with the new path.
        "DELETE FROM starred_items WHERE type = 'folder'
             AND team_id IN (SELECT id FROM teams WHERE project_id = $1)
             AND (ref = $3 OR starts_with(ref, $3 || '/')) AND $2 <> ''",
        "UPDATE starred_items SET ref = $3 || substr(ref, length($2) + 1),
             name = regexp_replace($3 || substr(ref, length($2) + 1), '^.*/', '')
         WHERE type = 'folder' AND team_id IN (SELECT id FROM teams WHERE project_id = $1)
             AND (ref = $2 OR starts_with(ref, $2 || '/'))",
    ] {
        let change = sqlx::query(sql).bind(project).bind(&path).bind(&to);
        change.execute(&mut *db).await?;
    }
    insert(&mut db, &access, &to).await?;
    db.commit().await?;
    Ok(Json(json!({"path": to})))
}

/// Takes the folder `path` and those inside of it away. What lies in them goes to the folder
/// around it. The answer has all that is needed to undo it.
#[utoipa::path(post, path = "/api/projects/{team_id}/folders/delete/",
    operation_id = "deleteFolder", tag = TAG, params(("team_id" = i64, Path)),
    request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody)))]
async fn delete(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let path = named(&body, "path")?;
    let all = paths(&context, &access).await?;
    if !all.contains(&path) {
        return Err(ApiError::NotFound);
    }
    if is_fixed(&path) {
        let detail = "This folder is always there.";
        return Err(ApiError::invalid("path", detail));
    }
    let inside = format!("{path}/");
    let folders: Vec<_> = { all.into_iter() }
        .filter(|other| *other == path || other.starts_with(&inside))
        .collect();
    let project = access.team.project_id;
    let mut db = context.postgres.begin().await?;
    let moved: Vec<Value> = sqlx::query_scalar(
        "WITH old AS (SELECT type, ref, folder FROM folder_items
             WHERE project_id = $1 AND (folder = $2 OR starts_with(folder, $2 || '/')) FOR UPDATE)
         UPDATE folder_items item SET folder = $3 FROM old
         WHERE item.project_id = $1 AND item.type = old.type AND item.ref = old.ref
         RETURNING jsonb_build_object('type', old.type, 'ref', old.ref, 'from', old.folder)",
    )
    .bind(project)
    .bind(&path)
    .bind(parent(&path))
    .fetch_all(&mut *db)
    .await?;
    let shortcuts: Vec<Value> = sqlx::query_scalar(
        "DELETE FROM folder_shortcuts
         WHERE project_id = $1 AND (folder = $2 OR starts_with(folder, $2 || '/'))
         RETURNING jsonb_build_object('type', type, 'ref', ref, 'folder', folder)",
    )
    .bind(project)
    .bind(&path)
    .fetch_all(&mut *db)
    .await?;
    sqlx::query(
        "DELETE FROM folders
         WHERE project_id = $1 AND (path = $2 OR starts_with(path, $2 || '/'))",
    )
    .bind(project)
    .bind(&path)
    .execute(&mut *db)
    .await?;
    // The one around it stays, also if nothing else is in it.
    if !parent(&path).is_empty() {
        insert(&mut db, &access, parent(&path)).await?;
    }
    db.commit().await?;
    let answer = json!({"folders": folders, "moved": moved, "shortcuts": shortcuts});
    Ok(Json(answer))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct EntriesQuery {
    /// Only what lies directly in this folder. Empty: in none. Without it, everything.
    folder: Option<String>,
    search: Option<String>,
    /// PostHog's name of a kind.
    r#type: Option<String>,
    /// Only what the caller has made.
    mine: Option<bool>,
    /// `name`, or `newest`.
    sort: Option<String>,
}

type Row = (
    Option<i64>,
    String,
    String,
    String,
    Option<i64>,
    Option<DateTime<Utc>>,
);

/// What lies in the folders.
#[utoipa::path(get, path = "/api/projects/{team_id}/folders/entries/",
    operation_id = "listFolderEntries", tag = TAG,
    params(("team_id" = i64, Path), EntriesQuery),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn entries(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<EntriesQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let kind = query.r#type.as_deref().filter(|kind| !kind.is_empty());
    // In a list, since a filter that is kept while something else runs is not `Send`.
    let kinds = in_folders().into_iter();
    let kinds: Vec<_> = kinds
        .filter(|entity| kind.is_none_or(|kind| kind == entity.name))
        .collect();
    let kinds = kinds.into_iter();
    let (access, kinds) = allowed(&context, &headers, team, kinds, false).await?;
    let given = [("folder", &query.folder), ("search", &query.search)];
    for (key, text) in given {
        let text = text.as_deref().unwrap_or_default();
        if text.contains('\0') || text.chars().count() > 5000 {
            return Err(ApiError::invalid(key, "Not a valid text."));
        }
    }
    let folder = query.folder.map(|folder| clean("folder", &folder));
    let folder = folder.transpose()?;
    let search = query.search.unwrap_or_default();
    let words: Vec<String> = search.split_whitespace().map(contains).collect();
    let newest = query.sort.as_deref() == Some("newest");
    let order = match newest {
        true => "item.made_at DESC NULLS LAST, item.ref",
        false => "lower(item.title), item.ref",
    };
    let mut rows: Vec<(&str, Row)> = Vec::new();
    let mut is_cut = false;
    for entity in kinds {
        let (name, items) = (entity.name, entity.items());
        let unfiled = entity.folder.unwrap_or_default();
        let sql = format!(
            "SELECT place.shortcut, item.ref, item.title, place.folder, item.made_by, item.made_at
             FROM {items} item JOIN LATERAL (
                 SELECT NULL::bigint AS shortcut, coalesce((SELECT folder FROM folder_items
                     WHERE project_id = $3 AND type = '{name}' AND ref = item.ref),
                     '{unfiled}') AS folder
                 UNION ALL SELECT id, folder FROM folder_shortcuts
                     WHERE project_id = $3 AND type = '{name}' AND ref = item.ref
             ) place ON true
             WHERE ($4::text IS NULL OR place.folder = $4) AND item.title ILIKE ALL($5)
                 AND ($6::bigint IS NULL OR item.made_by = $6)
             ORDER BY {order} LIMIT $7"
        );
        let found: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(access.owner)
            .bind(access.team.id)
            .bind(access.team.project_id)
            .bind(&folder)
            .bind(&words)
            .bind(access.user.filter(|_| query.mine == Some(true)))
            .bind(MOST_ENTRIES + 1)
            .fetch_all(&context.postgres)
            .await?;
        is_cut |= found.len() as i64 > MOST_ENTRIES;
        let found = found.into_iter().take(MOST_ENTRIES as usize);
        rows.extend(found.map(|row| (name, row)));
    }
    match newest {
        true => rows.sort_by_key(|(_, row)| std::cmp::Reverse(row.5)),
        false => rows.sort_by_cached_key(|(_, row)| row.2.to_lowercase()),
    }
    let rows = rows.into_iter().map(|(kind, row)| {
        let (shortcut, id, title, folder, by, at) = row;
        json!({"type": kind, "ref": id, "name": title, "folder": folder, "shortcut": shortcut,
            "created_by": by, "created_at": at})
    });
    let results: Vec<Value> = rows.collect();
    Ok(Json(
        json!({"count": results.len(), "next": null, "previous": null,
        "more": is_cut, "results": results}),
    ))
}

/// Something with the id that rows of this module have, and its folder.
async fn find(
    db: &mut PgConnection,
    access: &Access,
    entity: &Entity,
    ids: &[&str],
) -> Result<Vec<(String, String)>, ApiError> {
    let sql = format!(
        "SELECT item.ref, coalesce(place.folder, '{}') FROM {} item
         LEFT JOIN folder_items place
             ON place.project_id = $3 AND place.type = '{}' AND place.ref = item.ref
         WHERE item.ref = ANY($4) OR item.number = ANY($4)",
        entity.folder.unwrap_or_default(),
        entity.items(),
        entity.name
    );
    let found = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(access.owner)
        .bind(access.team.id)
        .bind(access.team.project_id)
        .bind(ids)
        .fetch_all(db)
        .await?;
    Ok(found)
}

/// What can lie in a folder.
fn in_folders() -> Vec<&'static Entity> {
    let all = ENTITIES.iter();
    all.filter(|entity| entity.folder.is_some()).collect()
}

fn kind_of(name: &str) -> Option<&'static Entity> {
    let mut all = ENTITIES.iter();
    all.find(|entity| entity.name == name && entity.folder.is_some())
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct ThingQuery {
    r#type: String,
    r#ref: String,
}

/// The folder of one object.
#[utoipa::path(get, path = "/api/projects/{team_id}/folders/of/", operation_id = "getFolderOf",
    tag = TAG, params(("team_id" = i64, Path), ThingQuery),
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn place_of(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ThingQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let kind = kind_of(&query.r#type);
    let scope = kind.map_or(READ, |kind| Scope::read(kind.scope));
    let access = access(&context, &headers, team, scope).await?;
    if query.r#ref.contains('\0') {
        return Err(ApiError::NotFound);
    }
    let kind = kind.ok_or(ApiError::NotFound)?;
    let mut db = context.postgres.acquire().await?;
    let found = find(&mut db, &access, kind, &[&query.r#ref]).await?;
    let (_, folder) = found.into_iter().next().ok_or(ApiError::NotFound)?;
    Ok(Json(json!({"folder": folder})))
}

/// `type` and `ref` of each of the `items`.
fn things(body: &Body) -> Result<Vec<(&str, &str)>, ApiError> {
    let items = body.0.get("items").and_then(Value::as_array);
    let items = items.map(|items| {
        let each = items.iter().map(|item| {
            let kind = item.get("type")?.as_str()?;
            Some((kind, item.get("ref")?.as_str()?))
        });
        each.collect::<Option<Vec<_>>>()
    });
    match items {
        Some(Some(items)) if items.len() <= MOST_MOVED => Ok(items),
        _ => {
            let detail = format!("A list of at most {MOST_MOVED} with `type` and `ref`.");
            Err(ApiError::invalid("items", detail))
        }
    }
}

/// Puts objects into another folder, which is made if it does not exist. The answer says where
/// they were.
#[utoipa::path(post, path = "/api/projects/{team_id}/folders/move/",
    operation_id = "moveToFolder", tag = TAG, params(("team_id" = i64, Path)),
    request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody)))]
async fn move_things(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let kinds = in_folders().into_iter();
    let (access, kinds) = allowed(&context, &headers, team, kinds, true).await?;
    let items = things(&body)?;
    let folder = clean("folder", &body.text("folder", 5000)?.unwrap_or_default())?;
    for (kind, _) in &items {
        if kind_of(kind).is_none() {
            let detail = "Things of this kind do not lie in folders.";
            return Err(ApiError::invalid("items", detail));
        }
        if !kinds.iter().any(|entity| entity.name == *kind) {
            return Err(ApiError::Forbidden);
        }
    }
    let project = access.team.project_id;
    let mut db = context.postgres.begin().await?;
    let mut moved = Vec::new();
    for entity in kinds {
        let ids = items.iter().filter(|(kind, _)| *kind == entity.name);
        let ids: Vec<&str> = ids.map(|(_, id)| *id).collect();
        if ids.is_empty() {
            continue;
        }
        let found = find(&mut db, &access, entity, &ids).await?;
        let elsewhere = found.into_iter().filter(|(_, from)| *from != folder);
        let (ids, from): (Vec<String>, Vec<String>) = elsewhere.unzip();
        sqlx::query(
            "INSERT INTO folder_items (project_id, type, ref, folder)
             SELECT $1, $2, unnest($3::text[]), $4
             ON CONFLICT (project_id, type, ref) DO UPDATE SET folder = excluded.folder",
        )
        .bind(project)
        .bind(entity.name)
        .bind(&ids)
        .bind(&folder)
        .execute(&mut *db)
        .await?;
        let each = ids.into_iter().zip(from);
        moved.extend(each.map(|(id, from)| json!({"type": entity.name, "ref": id, "from": from})));
    }
    // So that it stays when all of it is moved on.
    if !folder.is_empty() && !is_fixed(&folder) {
        insert_new(&mut db, &access, &folder).await?;
    }
    db.commit().await?;
    Ok(Json(json!({"moved": moved})))
}

/// Shows an object in a second `folder`: `type` and `ref`.
#[utoipa::path(post, path = "/api/projects/{team_id}/folders/shortcuts/",
    operation_id = "addFolderShortcut", tag = TAG, params(("team_id" = i64, Path)),
    request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody)))]
async fn add_shortcut(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let name = body.0.get("type").and_then(Value::as_str);
    let kind = name.and_then(kind_of);
    let scope = kind.map_or(WRITE, |kind| Scope::write(kind.scope));
    let access = access(&context, &headers, team, scope).await?;
    let kind = kind
        .ok_or_else(|| ApiError::invalid("type", "Things of this kind do not lie in folders."))?;
    let id = body.text("ref", 1000)?.unwrap_or_default();
    let folder = clean("folder", &body.text("folder", 5000)?.unwrap_or_default())?;
    let mut db = context.postgres.begin().await?;
    let found = find(&mut db, &access, kind, &[&id]).await?;
    let (id, _) = found.into_iter().next().ok_or(ApiError::NotFound)?;
    let made: i64 = sqlx::query_scalar(
        "INSERT INTO folder_shortcuts (project_id, type, ref, folder) VALUES ($1, $2, $3, $4)
         ON CONFLICT (project_id, type, ref, folder) DO UPDATE SET folder = excluded.folder
         RETURNING id",
    )
    .bind(access.team.project_id)
    .bind(kind.name)
    .bind(id)
    .bind(&folder)
    .fetch_one(&mut *db)
    .await?;
    if !folder.is_empty() && !is_fixed(&folder) {
        insert_new(&mut db, &access, &folder).await?;
    }
    db.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({"id": made}))))
}

/// The object itself stays.
#[utoipa::path(delete, path = "/api/projects/{team_id}/folders/shortcuts/{id}/",
    operation_id = "deleteFolderShortcut", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
async fn delete_shortcut(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let done = sqlx::query("DELETE FROM folder_shortcuts WHERE id = $1 AND project_id = $2")
        .bind(id)
        .bind(access.team.project_id)
        .execute(&context.postgres)
        .await?;
    match done.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_cleaned() {
        for (path, expected) in [
            ("Growth", "Growth"),
            (" Growth // Launch /", "Growth/Launch"),
            ("", ""),
            (" / ", ""),
        ] {
            assert_eq!(clean("path", path).unwrap(), expected, "{path}");
        }
        assert!(clean("path", &"a/".repeat(21)).is_err());
        assert!(clean("path", &"a".repeat(201)).is_err());
        let long = "a".repeat(199);
        assert!(clean("path", &[long.as_str(); 5].join("/")).is_ok());
        assert!(clean("path", &[long.as_str(); 6].join("/")).is_err());
        // Bytes count, not letters.
        let wide = "\u{1f4c1}".repeat(199);
        assert!(clean("path", &[wide.as_str(); 2].join("/")).is_err());
    }

    #[test]
    fn a_folder_brings_those_above_it() {
        let all: Vec<_> = with_parents("a/ü/c").collect();
        assert_eq!(all, ["a", "a/ü", "a/ü/c"]);
        assert_eq!(with_parents("").count(), 0);
        assert_eq!((parent("a/b/c"), parent("a")), ("a/b", ""));
    }

    #[test]
    fn folders_are_in_the_order_of_a_tree() {
        let paths = ["b", "Unfiled/Insights", "a b", "A", "A/z", "Unfiled"];
        let paths = paths.into_iter().map(str::to_owned).collect();
        let expected = ["A", "A/z", "a b", "b", "Unfiled", "Unfiled/Insights"];
        assert_eq!(sorted(paths), expected);
    }
}
