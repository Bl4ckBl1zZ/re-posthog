//! Lists of recordings that people keep. What is in one does not expire.

use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::{TeamId, UserId};
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use utoipa::ToSchema;
use uuid::Uuid;

use super::recordings::{Recording, check_exists, recordings_by_id};
use super::{READ, READ_PLAYLIST, WRITE_PLAYLIST, check_id, record};
use crate::jobs::{hold_expiry, lock_playlists};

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
    created_by: Option<UserId>,
    created_at: DateTime<Utc>,
}

const SELECT: &str = "SELECT short_id, name, description, filters, created_by, created_at, \
    (SELECT count(*) FROM recording_playlist_items WHERE playlist_id = id) AS recording_count \
    FROM recording_playlists WHERE team_id = $1 AND deleted_at IS NULL";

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

async fn find(context: &Context, team: TeamId, short_id: &str) -> Result<Playlist, ApiError> {
    check_id(short_id)?;
    let playlist = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} AND short_id = $2")));
    let playlist = playlist
        .bind(team)
        .bind(short_id)
        .fetch_one(&context.postgres)
        .await?;
    Ok(playlist)
}

/// Lists the playlists, the newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/playlists",
    operation_id = "listRecordingPlaylists", tag = "session_recordings",
    params(("team_id" = TeamId, Path)),
    responses((status = 200, body = PlaylistList), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
) -> Result<Json<PlaylistList>, ApiError> {
    let team = context
        .auth
        .team(&headers, team, READ_PLAYLIST)
        .await?
        .team
        .id;
    let sql = format!("{SELECT} ORDER BY created_at DESC, id DESC");
    let playlists = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(team);
    let results = playlists.fetch_all(&context.postgres).await?;
    Ok(Json(PlaylistList { results }))
}

/// Makes a playlist.
#[utoipa::path(post, path = "/api/projects/{team_id}/session_recordings/playlists",
    operation_id = "createRecordingPlaylist", tag = "session_recordings",
    params(("team_id" = TeamId, Path)), request_body = PlaylistInput,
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
    let short_id = Uuid::new_v4().simple().to_string()[..12].to_owned();
    let filters = input.filters().unwrap_or_else(|| Map::new().into());
    let mut transaction = context.postgres.begin().await?;
    sqlx::query(
        "INSERT INTO recording_playlists (team_id, short_id, name, description, filters, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(access.team.id)
    .bind(&short_id)
    .bind(input.name.unwrap_or_default())
    .bind(input.description.unwrap_or_default())
    .bind(filters)
    .bind(access.user_id)
    .execute(&mut *transaction)
    .await?;
    let item = (SCOPE, short_id.as_str());
    record(&mut transaction, &access, item, "created", json!({})).await?;
    transaction.commit().await?;
    let playlist = find(&context, access.team.id, &short_id).await?;
    Ok((StatusCode::CREATED, Json(playlist)))
}

/// One playlist.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/playlists/{short_id}",
    operation_id = "getRecordingPlaylist", tag = "session_recordings",
    params(("team_id" = TeamId, Path), ("short_id" = String, Path)),
    responses((status = 200, body = Playlist), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(context): State<Context>,
    Path((team, short_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
) -> Result<Json<Playlist>, ApiError> {
    let team = context
        .auth
        .team(&headers, team, READ_PLAYLIST)
        .await?
        .team
        .id;
    Ok(Json(find(&context, team, &short_id).await?))
}

/// Changes a playlist.
#[utoipa::path(patch, path = "/api/projects/{team_id}/session_recordings/playlists/{short_id}",
    operation_id = "updateRecordingPlaylist", tag = "session_recordings",
    params(("team_id" = TeamId, Path), ("short_id" = String, Path)),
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
    let fields = [
        ("name", input.name.is_some()),
        ("description", input.description.is_some()),
        ("filters", input.filters.is_some()),
    ];
    let fields = fields.iter().filter(|(_, given)| *given);
    let fields: Vec<_> = fields.map(|(name, _)| *name).collect();
    let mut transaction = context.postgres.begin().await?;
    let updated = sqlx::query(
        "UPDATE recording_playlists SET name = coalesce($3, name), \
         description = coalesce($4, description), filters = coalesce($5, filters) \
         WHERE team_id = $1 AND short_id = $2 AND deleted_at IS NULL",
    )
    .bind(team)
    .bind(&short_id)
    .bind(&input.name)
    .bind(&input.description)
    .bind(input.filters())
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
    Ok(Json(find(&context, team, &short_id).await?))
}

/// Deletes a playlist. Its recordings stay until they expire.
#[utoipa::path(delete, path = "/api/projects/{team_id}/session_recordings/playlists/{short_id}",
    operation_id = "deleteRecordingPlaylist", tag = "session_recordings",
    params(("team_id" = TeamId, Path), ("short_id" = String, Path)),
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
    params(("team_id" = TeamId, Path), ("short_id" = String, Path)),
    responses((status = 200, body = PlaylistRecordings), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn recordings(
    State(context): State<Context>,
    Path((team, short_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
) -> Result<Json<PlaylistRecordings>, ApiError> {
    context.auth.team(&headers, team, READ_PLAYLIST).await?;
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    find(&context, team, &short_id).await?;
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT item.session_id FROM recording_playlist_items item \
         JOIN recording_playlists playlist ON playlist.id = item.playlist_id \
         WHERE playlist.team_id = $1 AND playlist.short_id = $2",
    )
    .bind(team)
    .bind(&short_id)
    .fetch_all(&context.postgres)
    .await?;
    let results = recordings_by_id(&context, team, &ids).await?;
    Ok(Json(PlaylistRecordings { results }))
}

/// Adds a recording to a playlist, so that it does not expire. Doing it again is fine.
#[utoipa::path(put,
    path = "/api/projects/{team_id}/session_recordings/playlists/{short_id}/recordings/{session_id}",
    operation_id = "addRecordingToPlaylist", tag = "session_recordings",
    params(("team_id" = TeamId, Path), ("short_id" = String, Path), ("session_id" = String, Path)),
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
    let playlist: i64 = sqlx::query_scalar(
        "SELECT id FROM recording_playlists \
         WHERE team_id = $1 AND short_id = $2 AND deleted_at IS NULL FOR UPDATE",
    )
    .bind(team)
    .bind(&short_id)
    .fetch_one(&mut *transaction)
    .await?;
    // After the locks: from here on, neither expiry nor a deletion can remove it.
    check_exists(&context, team, &session_id).await?;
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
    params(("team_id" = TeamId, Path), ("short_id" = String, Path), ("session_id" = String, Path)),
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
    let removed = sqlx::query(
        "DELETE FROM recording_playlist_items item USING recording_playlists playlist \
         WHERE playlist.id = item.playlist_id AND playlist.team_id = $1 \
         AND playlist.short_id = $2 AND playlist.deleted_at IS NULL AND item.session_id = $3",
    );
    let removed = removed.bind(team).bind(&short_id).bind(&session_id);
    let removed = removed.execute(&mut *transaction).await?;
    if removed.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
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
