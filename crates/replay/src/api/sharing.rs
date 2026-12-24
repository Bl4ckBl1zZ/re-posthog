//! Links that play one recording to people without an account.
//!
//! The links are in `shared_links`, as those to dashboards and insights. A link with a
//! password, as the migration can bring, opens with the pass that
//! `/api/shared/{token}/unlock/` gives for it.

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use app_core::sharing::is_open;
use app_core::teams::check_public_links;
use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use super::data::{self, BlockList, BlockPage, Times};
use super::recordings::{check_exists, recordings_by_id};
use super::{READ, record};
use crate::jobs::lock_playlists;
use crate::store::is_session_id;

const READ_SHARING: Scope = Scope::read("sharing_configuration");
const WRITE_SHARING: Scope = Scope::write("sharing_configuration");

/// Who can open a recording with a link.
#[derive(Debug, Default, Serialize, sqlx::FromRow, ToSchema)]
pub struct RecordingSharing {
    enabled: bool,
    /// The secret part of the link. Missing until it was shared for the first time.
    access_token: Option<String>,
    created_at: Option<DateTime<Utc>>,
    /// The link lets in only who gives its password, which it has from PostHog. A new link
    /// of the same recording has the same one.
    password_required: bool,
    /// Whether the link also shows the console and the requests.
    show_inspector: bool,
}

/// The caller must be able to see the recording too.
async fn access(
    context: &Context,
    headers: &HeaderMap,
    team: TeamId,
    session_id: &str,
    scope: Scope,
) -> Result<TeamAccess, ApiError> {
    let access = context.auth.team(headers, team, scope).await?;
    context.auth.team(headers, team, READ).await?;
    check_exists(context, access.team.id, session_id).await?;
    Ok(access)
}

async fn state(
    connection: &mut PgConnection,
    team: TeamId,
    session_id: &str,
) -> sqlx::Result<RecordingSharing> {
    let found = sqlx::query_as(
        "SELECT enabled AND team_id IN (SELECT id FROM public_teams) AS enabled, \
         token AS access_token, created_at, needs_password AS password_required, \
         coalesce(settings -> 'showInspector' = 'true', false) AS show_inspector \
         FROM shared_links WHERE team_id = $1 AND recording_session_id = $2 \
         AND (expires_at IS NULL OR expires_at > now()) \
         ORDER BY expires_at IS NOT NULL, created_at DESC, token LIMIT 1",
    );
    let found = found.bind(team).bind(session_id);
    let found = found.fetch_optional(connection).await?;
    Ok(found.unwrap_or(RecordingSharing {
        show_inspector: true,
        ..RecordingSharing::default()
    }))
}

/// Whether a recording is shared, and its link.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/{session_id}/sharing",
    operation_id = "getRecordingSharing", tag = "session_recordings",
    params(("team_id" = i64, Path), ("session_id" = String, Path)),
    responses((status = 200, body = RecordingSharing), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn show(
    State(context): State<Context>,
    Path((team, session_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
) -> Result<Json<RecordingSharing>, ApiError> {
    let access = access(&context, &headers, team, &session_id, READ_SHARING).await?;
    let mut connection = context.postgres.acquire().await?;
    let state = state(&mut connection, access.team.id, &session_id).await?;
    Ok(Json(state))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ShareRecording {
    enabled: bool,
    /// `false` lets in everybody who has the link.
    password_required: Option<bool>,
    /// Whether the link also shows the console and the requests. They do for a new one.
    show_inspector: Option<bool>,
}

/// Shares a recording, or stops that. The link stays the same.
#[utoipa::path(patch, path = "/api/projects/{team_id}/session_recordings/{session_id}/sharing",
    operation_id = "shareRecording", tag = "session_recordings",
    params(("team_id" = i64, Path), ("session_id" = String, Path)), request_body = ShareRecording,
    responses((status = 200, body = RecordingSharing), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn change(
    State(context): State<Context>,
    Path((team, session_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
    body: Result<Json<ShareRecording>, JsonRejection>,
) -> Result<Json<RecordingSharing>, ApiError> {
    let access = access(&context, &headers, team, &session_id, WRITE_SHARING).await?;
    let Json(body) = super::playlists::read_body(body)?;
    write(&context, &access, &session_id, &body, false).await
}

/// Shares a recording with a new link. The old ones stop working at once.
#[utoipa::path(post,
    path = "/api/projects/{team_id}/session_recordings/{session_id}/sharing/refresh",
    operation_id = "renewRecordingLink", tag = "session_recordings",
    params(("team_id" = i64, Path), ("session_id" = String, Path)),
    responses((status = 200, body = RecordingSharing), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn renew(
    State(context): State<Context>,
    Path((team, session_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
) -> Result<Json<RecordingSharing>, ApiError> {
    let access = access(&context, &headers, team, &session_id, WRITE_SHARING).await?;
    let body = ShareRecording {
        enabled: true,
        password_required: None,
        show_inspector: None,
    };
    write(&context, &access, &session_id, &body, true).await
}

async fn write(
    context: &Context,
    access: &TeamAccess,
    session_id: &str,
    body: &ShareRecording,
    renew: bool,
) -> Result<Json<RecordingSharing>, ApiError> {
    let team = access.team.id;
    let enabled = body.enabled;
    if enabled {
        check_public_links(&context.postgres, team).await?;
    }
    let mut transaction = context.postgres.begin().await?;
    // Alone, so that two requests do not make two links, and none is made for a recording
    // that is being deleted.
    lock_playlists(&mut transaction, team, true).await?;
    let is_deleted: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM recording_deletions WHERE team_id = $1 AND session_id = $2)",
    )
    .bind(team)
    .bind(session_id)
    .fetch_one(&mut *transaction)
    .await?;
    if is_deleted {
        return Err(ApiError::NotFound);
    }
    let before = state(&mut transaction, team, session_id).await?;
    let is_new = renew || before.access_token.is_none();
    let kept = before.access_token.filter(|_| !renew);
    let token = kept.unwrap_or_else(|| Uuid::new_v4().simple().to_string());
    if is_new {
        // As those of the same recording from before: with their passwords, and showing the
        // console and the network or not.
        sqlx::query(
            "INSERT INTO shared_links (token, team_id, recording_session_id, enabled, created_by, \
                 needs_password, settings) \
             SELECT $1, $2, $3, $4, $5, coalesce(bool_or(needs_password), false), \
                 coalesce((array_agg(settings ORDER BY created_at DESC))[1], \
                     '{\"showInspector\": true}') \
             FROM shared_links WHERE team_id = $2 AND recording_session_id = $3",
        )
        .bind(&token)
        .bind(team)
        .bind(session_id)
        .bind(enabled)
        .bind(access.user_id)
        .execute(&mut *transaction)
        .await?;
        let old = "team_id = $2 AND recording_session_id = $3 AND token <> $1";
        for change in [
            format!(
                "UPDATE shared_link_passwords SET token = $1 \
                 WHERE token IN (SELECT token FROM shared_links WHERE {old})"
            ),
            format!("DELETE FROM shared_links WHERE {old}"),
        ] {
            sqlx::query(sqlx::AssertSqlSafe(change))
                .bind(&token)
                .bind(team)
                .bind(session_id)
                .execute(&mut *transaction)
                .await?;
        }
    } else {
        // Off means that every link is off, also older ones.
        sqlx::query(
            "UPDATE shared_links SET enabled = $3 WHERE team_id = $1 \
             AND recording_session_id = $2 AND (token = $4 OR NOT $3)",
        )
        .bind(team)
        .bind(session_id)
        .bind(enabled)
        .bind(&token)
        .execute(&mut *transaction)
        .await?;
    }
    if let Some(protected) = body.password_required {
        // On is for every link, off only for this one.
        sqlx::query(
            "UPDATE shared_links SET needs_password = $3 WHERE team_id = $1 \
             AND recording_session_id = $2 AND (token = $4 OR $3)",
        )
        .bind(team)
        .bind(session_id)
        .bind(protected)
        .bind(&token)
        .execute(&mut *transaction)
        .await?;
    }
    if let Some(shown) = body.show_inspector {
        sqlx::query(
            "UPDATE shared_links \
             SET settings = settings || jsonb_build_object('showInspector', $3::boolean) \
             WHERE team_id = $1 AND recording_session_id = $2",
        )
        .bind(team)
        .bind(session_id)
        .bind(shown)
        .execute(&mut *transaction)
        .await?;
    }
    let is_changed = body.password_required.is_some() || body.show_inspector.is_some();
    if renew || before.enabled != enabled || is_changed {
        let detail = json!({"changes": ["sharing"], "enabled": enabled});
        let item = ("Replay", session_id);
        record(&mut transaction, access, item, "updated", detail).await?;
    }
    let after = state(&mut transaction, team, session_id).await?;
    transaction.commit().await?;
    Ok(Json(after))
}

/// For recordings that are deleted.
pub async fn remove_links(
    transaction: &mut PgConnection,
    team: TeamId,
    session_ids: &[String],
) -> sqlx::Result<()> {
    let delete = "DELETE FROM shared_links WHERE team_id = $1 AND recording_session_id = ANY($2)";
    let delete = sqlx::query(delete).bind(team).bind(session_ids);
    delete.execute(transaction).await?;
    Ok(())
}

/// What a link opens. Nobody has to be signed in, so a link that is off, over or unknown
/// is all the same to the caller.
async fn open(
    context: &Context,
    token: &str,
    headers: &HeaderMap,
) -> Result<(TeamId, String), ApiError> {
    super::check_id(token)?;
    let link: Option<(TeamId, String, bool, Vec<i64>)> = sqlx::query_as(
        "SELECT team_id, recording_session_id, needs_password, \
         ARRAY(SELECT id FROM shared_link_passwords password WHERE password.token = link.token) FROM shared_links link WHERE token = $1 AND enabled \
         AND recording_session_id IS NOT NULL AND (expires_at IS NULL OR expires_at > now()) \
         AND team_id IN (SELECT id FROM public_teams)",
    )
    .bind(token)
    .fetch_optional(&context.postgres)
    .await?;
    let (team, session_id, needs_password, passwords) = link.ok_or(ApiError::NotFound)?;
    if !is_open(&context.secrets, token, needs_password, &passwords, headers) {
        return Err(ApiError::Forbidden);
    }
    if !is_session_id(&session_id) {
        return Err(ApiError::NotFound);
    }
    Ok((team, session_id))
}

/// A recording as strangers see it: nothing about who it is, except what was recorded.
#[derive(Serialize, ToSchema)]
pub struct SharedRecording {
    start_time: DateTime<Utc>,
    end_time: DateTime<Utc>,
    /// Seconds.
    recording_duration: f64,
    active_seconds: f64,
    /// `web` or `mobile`.
    snapshot_source: String,
}

/// The recording of a link. Needs no account.
#[utoipa::path(get, path = "/api/shared_recordings/{token}",
    operation_id = "getSharedRecording", tag = "shared_recordings",
    params(("token" = String, Path)),
    responses((status = 200, body = SharedRecording), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn shared(
    State(context): State<Context>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Result<Json<SharedRecording>, ApiError> {
    let (team, session_id) = open(&context, &token, &headers).await?;
    let found = recordings_by_id(&context, team, &[session_id]).await?;
    let recording = found.into_iter().next().ok_or(ApiError::NotFound)?;
    Ok(Json(SharedRecording {
        start_time: recording.start_time,
        end_time: recording.end_time,
        recording_duration: recording.recording_duration,
        active_seconds: recording.active_seconds,
        snapshot_source: recording.snapshot_source,
    }))
}

/// The blocks of a shared recording, as `listRecordingBlocks`.
#[utoipa::path(get, path = "/api/shared_recordings/{token}/blocks",
    operation_id = "listSharedRecordingBlocks", tag = "shared_recordings",
    params(("token" = String, Path), BlockPage),
    responses((status = 200, body = BlockList), (status = 400, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn shared_blocks(
    State(context): State<Context>,
    Path(token): Path<String>,
    headers: HeaderMap,
    page: Result<Query<BlockPage>, QueryRejection>,
) -> Result<Json<BlockList>, ApiError> {
    let (team, session_id) = open(&context, &token, &headers).await?;
    data::list_blocks(&context, team, &session_id, page).await
}

/// The events of a shared recording, as `getRecordingSnapshots`.
#[utoipa::path(get, path = "/api/shared_recordings/{token}/snapshots",
    operation_id = "getSharedRecordingSnapshots", tag = "shared_recordings",
    params(("token" = String, Path), Times),
    responses((status = 200, body = String, content_type = "application/x-ndjson"),
        (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn shared_snapshots(
    State(context): State<Context>,
    Path(token): Path<String>,
    headers: HeaderMap,
    times: Result<Query<Times>, QueryRejection>,
) -> Result<Response, ApiError> {
    let (team, session_id) = open(&context, &token, &headers).await?;
    data::play(&context, team, &session_id, &headers, times).await
}
