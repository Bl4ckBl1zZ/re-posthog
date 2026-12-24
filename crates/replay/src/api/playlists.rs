//! Lists of recordings that people keep. What is in one does not expire.

use std::collections::{HashMap, HashSet};

use app_core::auth::TeamAccess;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::{TeamId, UserId};
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::recordings::{HideViewed, Recording, recordings_by_id};
use super::views::{add_viewers, commented, playable, playable_in, read_ids, viewed};
use super::{READ, READ_COMMENT, READ_PLAYLIST, WRITE_PLAYLIST, check_id, record};
use crate::jobs::{hold_expiry, lock_playlists};
use crate::store::IDS_PER_QUERY;

/// Of entries in the activity log.
const SCOPE: &str = "SessionRecordingPlaylist";
const MAX_ITEMS: i64 = 1000;
const MAX_NAME: usize = 400;

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Playlist {
    /// Used in addresses.
    short_id: String,
    name: String,
    description: String,
    /// Filters of the web app, kept as they are.
    #[schema(value_type = Object)]
    filters: Value,
    recording_count: i64,
    /// How many of them the caller has watched.
    watched_count: i64,
    /// Those are the first in the list of the web app.
    pinned: bool,
    /// Whether the recording asked for with `session_id` is in it.
    contains: Option<bool>,
    created_by: Option<UserId>,
    /// Name or address of that user.
    created_by_name: Option<String>,
    created_at: DateTime<Utc>,
    /// The last time that its name, text, filters or recordings changed.
    updated_at: DateTime<Utc>,
}

/// `$1` is the team, `$2` the caller and `$3` a recording to look for.
const SELECT: &str = "SELECT short_id, name, description, filters, pinned, created_by, created_at, \
    coalesce(updated_at, created_at) AS updated_at, \
    (SELECT coalesce(nullif(maker.name, ''), maker.email) FROM users maker \
        WHERE maker.id = playlist.created_by) AS created_by_name, \
    (SELECT count(*) FROM recording_playlist_items item \
        WHERE item.playlist_id = playlist.id) AS recording_count, \
    (SELECT count(*) FROM recording_playlist_items item \
        JOIN recording_views seen ON seen.team_id = playlist.team_id \
            AND seen.session_id = item.session_id AND seen.user_id = $2 \
        WHERE item.playlist_id = playlist.id) AS watched_count, \
    CASE WHEN $3::text IS NOT NULL THEN EXISTS (SELECT FROM recording_playlist_items item \
        WHERE item.playlist_id = playlist.id AND item.session_id = $3) END AS contains \
    FROM recording_playlists playlist WHERE team_id = $1 AND deleted_at IS NULL";

#[derive(Serialize, ToSchema)]
pub struct PlaylistList {
    results: Vec<Playlist>,
}

#[derive(Serialize, ToSchema)]
pub struct PlaylistRecordings {
    /// From the newest to the oldest.
    results: Vec<Recording>,
}

/// What is missing stays as it is, or is empty for a new playlist.
#[derive(Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct PlaylistInput {
    name: Option<String>,
    description: Option<String>,
    #[schema(value_type = Option<Object>)]
    filters: Option<Map<String, Value>>,
    pinned: Option<bool>,
    /// For a new one: short id of a playlist whose filters and recordings it gets. Without a
    /// name, it is called after that one.
    copy_of: Option<String>,
    /// `false` brings a deleted playlist back, with those of its recordings that still exist.
    deleted: Option<bool>,
}

impl PlaylistInput {
    fn check(&self) -> Result<(), ApiError> {
        for (field, text) in [("name", &self.name), ("description", &self.description)] {
            let text = text.as_deref().unwrap_or_default();
            if text.contains('\0') {
                return Err(ApiError::invalid(field, "NUL is not allowed."));
            }
            if field == "name" && text.chars().count() > MAX_NAME {
                let detail = format!("At most {MAX_NAME} characters.");
                return Err(ApiError::invalid(field, detail));
            }
        }
        let filters = self
            .filters
            .as_ref()
            .map(|filters| Value::from(filters.clone()));
        if filters.is_some_and(|filters| filters.to_string().contains("\\u0000")) {
            return Err(ApiError::invalid("filters", "NUL is not allowed."));
        }
        Ok(())
    }

    fn filters(&self) -> Option<Value> {
        self.filters.clone().map(Value::from)
    }
}

pub fn read_body<T>(body: Result<Json<T>, JsonRejection>) -> Result<Json<T>, ApiError> {
    body.map_err(|error| ApiError::Invalid {
        code: "invalid_input",
        detail: error.body_text(),
        attr: None,
    })
}

async fn find(
    context: &Context,
    (team, user): (TeamId, Option<UserId>),
    short_id: &str,
) -> Result<Playlist, ApiError> {
    check_id(short_id)?;
    let playlist = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} AND short_id = $4")));
    let playlist = playlist
        .bind(team)
        .bind(user)
        .bind(None::<&str>)
        .bind(short_id)
        .fetch_one(&context.postgres)
        .await?;
    Ok(playlist)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Containing {
    /// Tells in `contains` which playlists have this recording.
    session_id: Option<String>,
}

/// Lists the playlists, the newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/playlists",
    operation_id = "listRecordingPlaylists", tag = "session_recordings",
    params(("team_id" = i64, Path), Containing),
    responses((status = 200, body = PlaylistList), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    Query(Containing { session_id }): Query<Containing>,
) -> Result<Json<PlaylistList>, ApiError> {
    let access = context.auth.team(&headers, team, READ_PLAYLIST).await?;
    if let Some(id) = &session_id {
        check_id(id)?;
    }
    let sql = format!("{SELECT} ORDER BY created_at DESC, id DESC");
    let playlists = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(access.team.id)
        .bind(access.user_id)
        .bind(session_id);
    let results = playlists.fetch_all(&context.postgres).await?;
    Ok(Json(PlaylistList { results }))
}

/// Makes a playlist.
#[utoipa::path(post, path = "/api/projects/{team_id}/session_recordings/playlists",
    operation_id = "createRecordingPlaylist", tag = "session_recordings",
    params(("team_id" = i64, Path)), request_body = PlaylistInput,
    responses((status = 201, body = Playlist), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn create(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Result<Json<PlaylistInput>, JsonRejection>,
) -> Result<(StatusCode, Json<Playlist>), ApiError> {
    let access = context.auth.team(&headers, team, WRITE_PLAYLIST).await?;
    let Json(input) = read_body(body)?;
    input.check()?;
    let team = access.team.id;
    let short_id = Uuid::new_v4().simple().to_string()[..12].to_owned();
    let mut transaction = context.postgres.begin().await?;
    let copied: Option<(i64, String, String, Value)> = match &input.copy_of {
        Some(source) => {
            check_id(source)?;
            // As when they are added one by one.
            hold_expiry(&mut transaction, team).await?;
            lock_playlists(&mut transaction, team, false).await?;
            let source = sqlx::query_as(
                "SELECT id, name, description, filters FROM recording_playlists \
                 WHERE team_id = $1 AND short_id = $2 AND deleted_at IS NULL",
            );
            let source = source.bind(team).bind(&input.copy_of);
            Some(source.fetch_one(&mut *transaction).await?)
        }
        None => None,
    };
    let (source, name, description, filters) = match copied {
        Some((id, name, description, filters)) => {
            let name: String = name.chars().take(MAX_NAME - 7).collect();
            (Some(id), format!("{name} (copy)"), description, filters)
        }
        None => (None, String::new(), String::new(), Map::new().into()),
    };
    let filters = input.filters().unwrap_or(filters);
    let playlist: i64 = sqlx::query_scalar(
        "INSERT INTO recording_playlists \
             (team_id, short_id, name, description, filters, created_by, pinned, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, now()) RETURNING id",
    )
    .bind(team)
    .bind(&short_id)
    .bind(input.name.unwrap_or(name))
    .bind(input.description.unwrap_or(description))
    .bind(filters)
    .bind(access.user_id)
    .bind(input.pinned.unwrap_or_default())
    .fetch_one(&mut *transaction)
    .await?;
    if let Some(source) = source {
        sqlx::query(
            "INSERT INTO recording_playlist_items (playlist_id, session_id) \
             SELECT $1, session_id FROM recording_playlist_items WHERE playlist_id = $2",
        )
        .bind(playlist)
        .bind(source)
        .execute(&mut *transaction)
        .await?;
    }
    let item = (SCOPE, short_id.as_str());
    record(&mut transaction, &access, item, "created", json!({})).await?;
    transaction.commit().await?;
    let playlist = find(&context, (team, access.user_id), &short_id).await?;
    Ok((StatusCode::CREATED, Json(playlist)))
}

/// One playlist.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/playlists/{short_id}",
    operation_id = "getRecordingPlaylist", tag = "session_recordings",
    params(("team_id" = i64, Path), ("short_id" = String, Path)),
    responses((status = 200, body = Playlist), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(context): State<Context>,
    Path((team, short_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
) -> Result<Json<Playlist>, ApiError> {
    let access = context.auth.team(&headers, team, READ_PLAYLIST).await?;
    let caller = (access.team.id, access.user_id);
    Ok(Json(find(&context, caller, &short_id).await?))
}

/// Changes a playlist.
#[utoipa::path(patch, path = "/api/projects/{team_id}/session_recordings/playlists/{short_id}",
    operation_id = "updateRecordingPlaylist", tag = "session_recordings",
    params(("team_id" = i64, Path), ("short_id" = String, Path)),
    request_body = PlaylistInput,
    responses((status = 200, body = Playlist), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn update(
    State(context): State<Context>,
    Path((team, short_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
    body: Result<Json<PlaylistInput>, JsonRejection>,
) -> Result<Json<Playlist>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE_PLAYLIST).await?;
    let team = access.team.id;
    check_id(&short_id)?;
    let Json(input) = read_body(body)?;
    input.check()?;
    if input.deleted == Some(true) {
        return Err(ApiError::invalid("deleted", "Use DELETE for that."));
    }
    if input.deleted == Some(false) {
        restore(&context, &access, &short_id).await?;
    }
    let fields = [
        ("name", input.name.is_some()),
        ("description", input.description.is_some()),
        ("filters", input.filters.is_some()),
        ("pinned", input.pinned.is_some()),
    ];
    let fields = fields.iter().filter(|(_, given)| *given);
    let fields: Vec<_> = fields.map(|(name, _)| *name).collect();
    if fields.is_empty() {
        // Only brought back, or nothing.
        return Ok(Json(
            find(&context, (team, access.user_id), &short_id).await?,
        ));
    }
    let mut transaction = context.postgres.begin().await?;
    let updated = sqlx::query(
        "UPDATE recording_playlists SET name = coalesce($3, name), \
         description = coalesce($4, description), filters = coalesce($5, filters), \
         pinned = coalesce($6, pinned), \
         updated_at = CASE WHEN $7 THEN now() ELSE updated_at END \
         WHERE team_id = $1 AND short_id = $2 AND deleted_at IS NULL",
    )
    .bind(team)
    .bind(&short_id)
    .bind(&input.name)
    .bind(&input.description)
    .bind(input.filters())
    .bind(input.pinned)
    // A pin says nothing about what is in it.
    .bind(fields != ["pinned"])
    .execute(&mut *transaction)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let item = (SCOPE, short_id.as_str());
    record(
        &mut transaction,
        &access,
        item,
        "updated",
        json!({"fields": fields}),
    )
    .await?;
    transaction.commit().await?;
    Ok(Json(
        find(&context, (team, access.user_id), &short_id).await?,
    ))
}

/// Brings a deleted playlist back. Its recordings may have expired since.
async fn restore(context: &Context, access: &TeamAccess, short_id: &str) -> Result<(), ApiError> {
    let team = access.team.id;
    let mut transaction = context.postgres.begin().await?;
    hold_expiry(&mut transaction, team).await?;
    lock_playlists(&mut transaction, team, false).await?;
    let playlist: Option<i64> = sqlx::query_scalar(
        "UPDATE recording_playlists SET deleted_at = NULL \
         WHERE team_id = $1 AND short_id = $2 AND deleted_at IS NOT NULL RETURNING id",
    )
    .bind(team)
    .bind(short_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some(playlist) = playlist else {
        // It is there, or never was. What follows tells.
        return Ok(());
    };
    let items: Vec<String> = sqlx::query_scalar(
        "SELECT session_id FROM recording_playlist_items WHERE playlist_id = $1",
    )
    .bind(playlist)
    .fetch_all(&mut *transaction)
    .await?;
    let left = playable_in(context, &mut transaction, team, &items).await?;
    sqlx::query(
        "DELETE FROM recording_playlist_items WHERE playlist_id = $1 AND session_id <> ALL($2)",
    )
    .bind(playlist)
    .bind(left)
    .execute(&mut *transaction)
    .await?;
    let detail = json!({"fields": ["deleted"]});
    record(
        &mut transaction,
        access,
        (SCOPE, short_id),
        "updated",
        detail,
    )
    .await?;
    transaction.commit().await?;
    Ok(())
}

/// Deletes a playlist. Its recordings stay until they expire.
#[utoipa::path(delete, path = "/api/projects/{team_id}/session_recordings/playlists/{short_id}",
    operation_id = "deleteRecordingPlaylist", tag = "session_recordings",
    params(("team_id" = i64, Path), ("short_id" = String, Path)),
    responses((status = 204), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn delete(
    State(context): State<Context>,
    Path((team, short_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = context.auth.team(&headers, team, WRITE_PLAYLIST).await?;
    let team = access.team.id;
    check_id(&short_id)?;
    let mut transaction = context.postgres.begin().await?;
    let deleted = sqlx::query(
        "UPDATE recording_playlists SET deleted_at = now() \
         WHERE team_id = $1 AND short_id = $2 AND deleted_at IS NULL",
    );
    let deleted = deleted
        .bind(team)
        .bind(&short_id)
        .execute(&mut *transaction)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let item = (SCOPE, short_id.as_str());
    record(&mut transaction, &access, item, "deleted", json!({})).await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The recordings in a playlist.
#[utoipa::path(get,
    path = "/api/projects/{team_id}/session_recordings/playlists/{short_id}/recordings",
    operation_id = "listPlaylistRecordings", tag = "session_recordings",
    params(("team_id" = i64, Path), ("short_id" = String, Path)),
    responses((status = 200, body = PlaylistRecordings), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn recordings(
    State(context): State<Context>,
    Path((team, short_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
) -> Result<Json<PlaylistRecordings>, ApiError> {
    context.auth.team(&headers, team, READ_PLAYLIST).await?;
    let access = context.auth.team(&headers, team, READ).await?;
    let team = access.team.id;
    find(&context, (team, access.user_id), &short_id).await?;
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT item.session_id FROM recording_playlist_items item \
         JOIN recording_playlists playlist ON playlist.id = item.playlist_id \
         WHERE playlist.team_id = $1 AND playlist.short_id = $2",
    )
    .bind(team)
    .bind(&short_id)
    .fetch_all(&context.postgres)
    .await?;
    let mut results = recordings_by_id(&context, team, &ids).await?;
    add_viewers(&context, team, access.user_id, &mut results).await?;
    Ok(Json(PlaylistRecordings { results }))
}

/// Notes that the recordings of a playlist have changed.
async fn touch(transaction: &mut PgConnection, playlist: i64) -> sqlx::Result<()> {
    let touch = sqlx::query("UPDATE recording_playlists SET updated_at = now() WHERE id = $1");
    touch.bind(playlist).execute(transaction).await?;
    Ok(())
}

/// The id of a playlist, which nobody else changes until the transaction ends.
async fn lock(transaction: &mut PgConnection, team: TeamId, short_id: &str) -> sqlx::Result<i64> {
    let lock = sqlx::query_scalar(
        "SELECT id FROM recording_playlists \
         WHERE team_id = $1 AND short_id = $2 AND deleted_at IS NULL FOR UPDATE",
    );
    lock.bind(team).bind(short_id).fetch_one(transaction).await
}

#[derive(Deserialize, ToSchema)]
pub struct ManyRecordings {
    /// 1 to 500.
    session_recording_ids: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct ManyChanged {
    /// Those that were in the playlist already, or not in it, do not count.
    changed_count: u64,
}

/// Adds several recordings to a playlist. Those that do not exist are left out.
#[utoipa::path(post,
    path = "/api/projects/{team_id}/session_recordings/playlists/{short_id}/recordings/bulk_add",
    operation_id = "addRecordingsToPlaylist", tag = "session_recordings",
    params(("team_id" = i64, Path), ("short_id" = String, Path)), request_body = ManyRecordings,
    responses((status = 200, body = ManyChanged), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)))]
pub async fn add_many(
    State(context): State<Context>,
    Path((team, short_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
    body: Result<Json<ManyRecordings>, JsonRejection>,
) -> Result<Json<ManyChanged>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE_PLAYLIST).await?;
    let team = access.team.id;
    check_id(&short_id)?;
    let Json(body) = read_body(body)?;
    let ids = read_ids(
        "session_recording_ids",
        body.session_recording_ids,
        IDS_PER_QUERY,
    )?;
    let mut transaction = context.postgres.begin().await?;
    hold_expiry(&mut transaction, team).await?;
    lock_playlists(&mut transaction, team, false).await?;
    let playlist = lock(&mut transaction, team, &short_id).await?;
    let ids = playable_in(&context, &mut transaction, team, &ids).await?;
    let added: Vec<String> = sqlx::query_scalar(
        "INSERT INTO recording_playlist_items (playlist_id, session_id) \
         SELECT $1, id FROM unnest($2::text[]) id ON CONFLICT DO NOTHING RETURNING session_id",
    )
    .bind(playlist)
    .bind(ids)
    .fetch_all(&mut *transaction)
    .await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM recording_playlist_items WHERE playlist_id = $1")
            .bind(playlist)
            .fetch_one(&mut *transaction)
            .await?;
    if count > MAX_ITEMS {
        let detail = format!("A playlist holds at most {MAX_ITEMS} recordings.");
        return Err(ApiError::Conflict(detail));
    }
    let changed_count = added.len() as u64;
    if !added.is_empty() {
        touch(&mut transaction, playlist).await?;
        let item = (SCOPE, short_id.as_str());
        let detail = json!({"added": added});
        record(&mut transaction, &access, item, "updated", detail).await?;
    }
    transaction.commit().await?;
    Ok(Json(ManyChanged { changed_count }))
}

/// Takes several recordings out of a playlist. Those whose time is over are deleted soon.
#[utoipa::path(post,
    path = "/api/projects/{team_id}/session_recordings/playlists/{short_id}/recordings/bulk_remove",
    operation_id = "removeRecordingsFromPlaylist", tag = "session_recordings",
    params(("team_id" = i64, Path), ("short_id" = String, Path)), request_body = ManyRecordings,
    responses((status = 200, body = ManyChanged), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn remove_many(
    State(context): State<Context>,
    Path((team, short_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
    body: Result<Json<ManyRecordings>, JsonRejection>,
) -> Result<Json<ManyChanged>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE_PLAYLIST).await?;
    let team = access.team.id;
    check_id(&short_id)?;
    let Json(body) = read_body(body)?;
    let ids = read_ids(
        "session_recording_ids",
        body.session_recording_ids,
        IDS_PER_QUERY,
    )?;
    let mut transaction = context.postgres.begin().await?;
    let playlist = lock(&mut transaction, team, &short_id).await?;
    let removed: Vec<String> = sqlx::query_scalar(
        "DELETE FROM recording_playlist_items \
         WHERE playlist_id = $1 AND session_id = ANY($2) RETURNING session_id",
    )
    .bind(playlist)
    .bind(ids)
    .fetch_all(&mut *transaction)
    .await?;
    let changed_count = removed.len() as u64;
    if !removed.is_empty() {
        touch(&mut transaction, playlist).await?;
        let item = (SCOPE, short_id.as_str());
        let detail = json!({"removed": removed});
        record(&mut transaction, &access, item, "updated", detail).await?;
    }
    transaction.commit().await?;
    Ok(Json(ManyChanged { changed_count }))
}

/// Lists that nobody has to make.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BuiltIn {
    /// What the caller has watched, the last one first.
    History,
    /// Recordings with comments, the one with the newest comment first.
    Commented,
    /// Recordings with a link for people without an account.
    Shared,
    /// Recordings that are deleted within 10 days, the next one first.
    Expiring,
}

const BUILT_IN: [BuiltIn; 4] = [
    BuiltIn::History,
    BuiltIn::Commented,
    BuiltIn::Shared,
    BuiltIn::Expiring,
];
/// Recordings of such a list that are shown.
const MAX_BUILT_IN: usize = 100;

#[derive(Serialize, ToSchema)]
pub struct BuiltInPlaylist {
    kind: BuiltIn,
    /// Counts to 100.
    recording_count: usize,
    /// How many of them the caller has watched.
    watched_count: usize,
}

#[derive(Serialize, ToSchema)]
pub struct BuiltInPlaylists {
    results: Vec<BuiltInPlaylist>,
}

/// In the order of the list.
async fn built_in_ids(
    context: &Context,
    (team, user): (TeamId, Option<UserId>),
    kind: BuiltIn,
) -> Result<Vec<String>, ApiError> {
    let limit = MAX_BUILT_IN as i64;
    match kind {
        BuiltIn::History => Ok(sqlx::query_scalar(
            "SELECT session_id FROM recording_views WHERE team_id = $1 AND user_id = $2 \
             ORDER BY viewed_at DESC, session_id LIMIT $3",
        )
        .bind(team)
        .bind(user)
        .bind(limit)
        .fetch_all(&context.postgres)
        .await?),
        BuiltIn::Commented => {
            let mut ids = commented(context, team, "").await?;
            // Comments stay when their recording is gone, and must not take the places of others.
            let left: HashSet<String> = playable(context, team, &ids).await?.into_iter().collect();
            ids.retain(|id| left.contains(id));
            ids.truncate(MAX_BUILT_IN);
            Ok(ids)
        }
        BuiltIn::Shared => Ok(sqlx::query_scalar(
            "SELECT recording_session_id FROM shared_links \
             WHERE team_id = $1 AND recording_session_id IS NOT NULL AND enabled \
             AND (expires_at IS NULL OR expires_at > now()) \
             GROUP BY recording_session_id ORDER BY max(created_at) DESC LIMIT $2",
        )
        .bind(team)
        .bind(limit)
        .fetch_all(&context.postgres)
        .await?),
        BuiltIn::Expiring => {
            #[derive(Deserialize)]
            struct Row {
                session_id: String,
            }
            // Those in playlists stay.
            let kept: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT item.session_id FROM recording_playlist_items item \
                 JOIN recording_playlists playlist ON playlist.id = item.playlist_id \
                 WHERE playlist.team_id = $1 AND playlist.deleted_at IS NULL LIMIT 10000",
            )
            .bind(team)
            .fetch_all(&context.postgres)
            .await?;
            let query = context.clickhouse_read.statement(format!(
                "SELECT session_id FROM replay_blocks \
                 WHERE team_id = {{team:Int64}} \
                 AND NOT has({{kept:Array(String)}}, session_id) \
                 GROUP BY session_id \
                 HAVING max(expires_at) > now() AND max(expires_at) < now() + INTERVAL 10 DAY \
                 ORDER BY max(expires_at), session_id LIMIT {MAX_BUILT_IN}"
            ));
            let query = query.param("team", team).param_array("kept", kept);
            let rows: Vec<Row> = super::rows(query).await?;
            Ok(rows.into_iter().map(|row| row.session_id).collect())
        }
    }
}

/// Lists that are always there: what the caller has watched, what has comments, what is shared,
/// what expires soon. That of comments is missing for a key that may not read comments.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/built_in_playlists",
    operation_id = "listBuiltInRecordingPlaylists", tag = "session_recordings",
    params(("team_id" = i64, Path)),
    responses((status = 200, body = BuiltInPlaylists), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn built_in(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
) -> Result<Json<BuiltInPlaylists>, ApiError> {
    context.auth.team(&headers, team, READ_PLAYLIST).await?;
    let access = context.auth.team(&headers, team, READ).await?;
    let (team, user) = (access.team.id, access.user_id);
    let mut results = vec![];
    for kind in BUILT_IN {
        if kind == BuiltIn::Commented {
            match context.auth.team(&headers, team, READ_COMMENT).await {
                Ok(_) => {}
                Err(ApiError::Forbidden) => continue,
                Err(error) => return Err(error),
            }
        }
        let ids = built_in_ids(&context, (team, user), kind).await?;
        let ids = playable(&context, team, &ids).await?;
        let all: Vec<&str> = ids.iter().map(String::as_str).collect();
        let watched = viewed(&context, team, user, HideViewed::Mine, &all).await?;
        results.push(BuiltInPlaylist {
            kind,
            recording_count: ids.len(),
            watched_count: watched.len(),
        });
    }
    Ok(Json(BuiltInPlaylists { results }))
}

/// The recordings of a list that is always there, at most 100.
#[utoipa::path(get,
    path = "/api/projects/{team_id}/session_recordings/built_in_playlists/{kind}/recordings",
    operation_id = "listBuiltInPlaylistRecordings", tag = "session_recordings",
    params(("team_id" = i64, Path), ("kind" = BuiltIn, Path)),
    responses((status = 200, body = PlaylistRecordings), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn built_in_recordings(
    State(context): State<Context>,
    Path((team, kind)): Path<(TeamId, String)>,
    headers: HeaderMap,
) -> Result<Json<PlaylistRecordings>, ApiError> {
    context.auth.team(&headers, team, READ_PLAYLIST).await?;
    let access = context.auth.team(&headers, team, READ).await?;
    let kind: BuiltIn = serde_json::from_value(kind.into()).map_err(|_| ApiError::NotFound)?;
    if kind == BuiltIn::Commented {
        context.auth.team(&headers, team, READ_COMMENT).await?;
    }
    let (team, user) = (access.team.id, access.user_id);
    let ids = built_in_ids(&context, (team, user), kind).await?;
    let mut results = recordings_by_id(&context, team, &ids).await?;
    let place: HashMap<&str, usize> = ids.iter().map(String::as_str).zip(0..).collect();
    results.sort_by_key(|recording| place.get(recording.id.as_str()).copied());
    add_viewers(&context, team, user, &mut results).await?;
    Ok(Json(PlaylistRecordings { results }))
}

/// Adds a recording to a playlist, so that it does not expire. Doing it again is fine.
#[utoipa::path(put,
    path = "/api/projects/{team_id}/session_recordings/playlists/{short_id}/recordings/{session_id}",
    operation_id = "addRecordingToPlaylist", tag = "session_recordings",
    params(("team_id" = i64, Path), ("short_id" = String, Path), ("session_id" = String, Path)),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)))]
pub async fn add(
    State(context): State<Context>,
    Path((team, short_id, session_id)): Path<(TeamId, String, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = context.auth.team(&headers, team, WRITE_PLAYLIST).await?;
    let team = access.team.id;
    check_id(&short_id)?;
    check_id(&session_id)?;
    let mut transaction = context.postgres.begin().await?;
    hold_expiry(&mut transaction, team).await?;
    lock_playlists(&mut transaction, team, false).await?;
    // Locked, so that two requests cannot both take the last place.
    let playlist = lock(&mut transaction, team, &short_id).await?;
    // After the locks: from here on, neither expiry nor a deletion can remove it.
    let ids = std::slice::from_ref(&session_id);
    if playable_in(&context, &mut transaction, team, ids)
        .await?
        .is_empty()
    {
        return Err(ApiError::NotFound);
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM recording_playlist_items WHERE playlist_id = $1 AND session_id <> $2",
    )
    .bind(playlist)
    .bind(&session_id)
    .fetch_one(&mut *transaction)
    .await?;
    if count >= MAX_ITEMS {
        let detail = format!("A playlist holds at most {MAX_ITEMS} recordings.");
        return Err(ApiError::Conflict(detail));
    }
    let added = sqlx::query(
        "INSERT INTO recording_playlist_items (playlist_id, session_id) VALUES ($1, $2) \
         ON CONFLICT DO NOTHING",
    )
    .bind(playlist)
    .bind(&session_id)
    .execute(&mut *transaction)
    .await?;
    if added.rows_affected() > 0 {
        touch(&mut transaction, playlist).await?;
        let item = (SCOPE, short_id.as_str());
        let detail = json!({"added": session_id});
        record(&mut transaction, &access, item, "updated", detail).await?;
    }
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Takes a recording out of a playlist. If its time is over, it is deleted soon.
#[utoipa::path(delete,
    path = "/api/projects/{team_id}/session_recordings/playlists/{short_id}/recordings/{session_id}",
    operation_id = "removeRecordingFromPlaylist", tag = "session_recordings",
    params(("team_id" = i64, Path), ("short_id" = String, Path), ("session_id" = String, Path)),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn remove(
    State(context): State<Context>,
    Path((team, short_id, session_id)): Path<(TeamId, String, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = context.auth.team(&headers, team, WRITE_PLAYLIST).await?;
    let team = access.team.id;
    check_id(&short_id)?;
    check_id(&session_id)?;
    let mut transaction = context.postgres.begin().await?;
    let playlist = lock(&mut transaction, team, &short_id).await?;
    let removed = sqlx::query(
        "DELETE FROM recording_playlist_items WHERE playlist_id = $1 AND session_id = $2",
    );
    let removed = removed.bind(playlist).bind(&session_id);
    let removed = removed.execute(&mut *transaction).await?;
    if removed.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    touch(&mut transaction, playlist).await?;
    let item = (SCOPE, short_id.as_str());
    record(
        &mut transaction,
        &access,
        item,
        "updated",
        json!({"removed": session_id}),
    )
    .await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
