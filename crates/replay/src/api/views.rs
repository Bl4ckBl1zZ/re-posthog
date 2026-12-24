//! Who has watched which recording, and small facts about several recordings at once.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::{TeamId, UserId};
use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};

use super::READ;
use super::recordings::{HideViewed, Recording, existing};
use crate::store::{self, IDS_PER_QUERY, Sessions, is_session_id};

const MAX_MARKED: usize = 1000;
/// Names of others that are told for one recording.
const MAX_VIEWERS: usize = 20;

/// Those of the recordings that the caller or anybody has watched.
pub async fn viewed(
    context: &Context,
    team: TeamId,
    user: Option<UserId>,
    by: HideViewed,
    ids: &[&str],
) -> Result<HashSet<String>, ApiError> {
    if ids.is_empty() || (by == HideViewed::Mine && user.is_none()) {
        return Ok(HashSet::new());
    }
    let found: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT session_id FROM recording_views \
         WHERE team_id = $1 AND session_id = ANY($2) AND ($3 OR user_id = $4)",
    )
    .bind(team)
    .bind(ids)
    .bind(by == HideViewed::Anybody)
    .bind(user)
    .fetch_all(&context.postgres)
    .await?;
    Ok(found.into_iter().collect())
}

/// Notes at each recording who has watched it.
pub async fn add_viewers(
    context: &Context,
    team: TeamId,
    user: Option<UserId>,
    recordings: &mut [Recording],
) -> Result<(), ApiError> {
    if recordings.is_empty() {
        return Ok(());
    }
    let ids: Vec<&str> = recordings.iter().map(|one| one.id.as_str()).collect();
    let found: Vec<(String, UserId, String)> = sqlx::query_as(
        "SELECT seen.session_id, seen.user_id, coalesce(nullif(users.name, ''), users.email) \
         FROM recording_views seen JOIN users ON users.id = seen.user_id \
         WHERE seen.team_id = $1 AND seen.session_id = ANY($2) ORDER BY seen.viewed_at DESC",
    )
    .bind(team)
    .bind(ids)
    .fetch_all(&context.postgres)
    .await?;
    let mut all: HashMap<String, Vec<(UserId, String)>> = HashMap::new();
    for (session, viewer, name) in found {
        all.entry(session).or_default().push((viewer, name));
    }
    for recording in recordings {
        for (viewer, name) in all.remove(&recording.id).unwrap_or_default() {
            if Some(viewer) == user {
                recording.viewed = true;
            } else if recording.viewers.len() < MAX_VIEWERS {
                recording.viewers.push(name);
            }
        }
    }
    Ok(())
}

/// The recordings with a comment that has this text, the one with the newest comment first.
/// Every comment has the empty text.
pub async fn commented(
    context: &Context,
    team: TeamId,
    text: &str,
) -> Result<Vec<String>, ApiError> {
    // An answer to a deleted comment is shown nowhere.
    let ids = sqlx::query_scalar(
        "SELECT said.item_id FROM comments said \
         LEFT JOIN comments thread ON thread.id = said.source_comment \
         WHERE said.team_id = $1 AND said.scope = 'Replay' \
         AND said.deleted_at IS NULL AND thread.deleted_at IS NULL \
         AND strpos(lower(said.content), lower($2)) > 0 \
         GROUP BY said.item_id ORDER BY max(said.created_at) DESC, said.item_id LIMIT $3",
    )
    .bind(team)
    .bind(text)
    .bind(IDS_PER_QUERY as i64)
    .fetch_all(&context.postgres)
    .await?;
    Ok(ids)
}

/// For recordings that are gone.
pub async fn forget(
    transaction: &mut PgConnection,
    team: TeamId,
    session_ids: &[String],
) -> sqlx::Result<()> {
    let delete = "DELETE FROM recording_views WHERE team_id = $1 AND session_id = ANY($2)";
    let delete = sqlx::query(delete).bind(team).bind(session_ids);
    delete.execute(transaction).await?;
    Ok(())
}

pub fn read_ids(name: &str, ids: Vec<String>, max: usize) -> Result<Vec<String>, ApiError> {
    let ids: BTreeSet<String> = ids.into_iter().collect();
    if ids.is_empty() || ids.len() > max {
        return Err(ApiError::invalid(name, format!("Give 1 to {max} ids.")));
    }
    // What cannot be an id has no recording.
    Ok(ids.into_iter().filter(|id| is_session_id(id)).collect())
}

/// Those that a player could open.
pub async fn playable(
    context: &Context,
    team: TeamId,
    ids: &[String],
) -> Result<Vec<String>, ApiError> {
    let mut found = existing(context, team, ids).await?;
    let all: BTreeSet<String> = found.iter().cloned().collect();
    let deleted = store::deleted(context, &Sessions::from([(team, all)])).await?;
    if let Some(deleted) = deleted.get(&team) {
        found.retain(|id| !deleted.contains(id));
    }
    Ok(found)
}

/// As [`playable`], within a transaction. Many that each wait for a second connection of the
/// pool would block each other.
pub async fn playable_in(
    context: &Context,
    db: &mut PgConnection,
    team: TeamId,
    ids: &[String],
) -> Result<Vec<String>, ApiError> {
    let found = existing(context, team, ids).await?;
    let left = sqlx::query_scalar(
        "SELECT id FROM unnest($2::text[]) id WHERE NOT EXISTS (
             SELECT FROM recording_deletions d WHERE d.team_id = $1 AND d.session_id = id)
         ORDER BY id",
    );
    Ok(left.bind(team).bind(found).fetch_all(db).await?)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MarkViewed {
    /// 1 to 1000.
    session_recording_ids: Vec<String>,
    /// `false` takes the mark away.
    viewed: bool,
}

/// Marks recordings as watched by the caller, or as not watched.
///
/// Recordings that do not exist are left out.
#[utoipa::path(post, path = "/api/projects/{team_id}/session_recordings/viewed",
    operation_id = "markRecordingsViewed", tag = "session_recordings",
    params(("team_id" = i64, Path)), request_body = MarkViewed,
    responses((status = 204), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn mark(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Result<Json<MarkViewed>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    // Whoever may watch may also say so.
    let access = context.auth.team(&headers, team, READ).await?;
    let team = access.team.id;
    let user = access.user_id.ok_or(ApiError::Forbidden)?;
    let Json(body) = super::playlists::read_body(body)?;
    let ids = read_ids(
        "session_recording_ids",
        body.session_recording_ids,
        MAX_MARKED,
    )?;
    if body.viewed {
        let ids = playable(&context, team, &ids).await?;
        sqlx::query(
            "INSERT INTO recording_views (team_id, session_id, user_id) \
             SELECT $1, id, $3 FROM unnest($2::text[]) id \
             ON CONFLICT (team_id, session_id, user_id) DO UPDATE SET viewed_at = now()",
        )
        .bind(team)
        .bind(&ids)
        .bind(user)
        .execute(&context.postgres)
        .await?;
    } else {
        sqlx::query(
            "DELETE FROM recording_views \
             WHERE team_id = $1 AND session_id = ANY($2) AND user_id = $3",
        )
        .bind(team)
        .bind(&ids)
        .bind(user)
        .execute(&context.postgres)
        .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckRecordings {
    /// 1 to 500.
    session_ids: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct RecordingsExist {
    /// By the id of the session, whether there is a recording of it.
    results: BTreeMap<String, bool>,
}

/// Tells which sessions have a recording.
#[utoipa::path(post, path = "/api/projects/{team_id}/session_recordings/batch_check_exists",
    operation_id = "checkRecordingsExist", tag = "session_recordings",
    params(("team_id" = i64, Path)), request_body = CheckRecordings,
    responses((status = 200, body = RecordingsExist), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn exist(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Result<Json<CheckRecordings>, JsonRejection>,
) -> Result<Json<RecordingsExist>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    let Json(body) = super::playlists::read_body(body)?;
    let mut results: BTreeMap<String, bool> = body
        .session_ids
        .iter()
        .map(|id| (id.clone(), false))
        .collect();
    let ids = read_ids("session_ids", body.session_ids, IDS_PER_QUERY)?;
    for id in playable(&context, team, &ids).await? {
        results.insert(id, true);
    }
    Ok(Json(RecordingsExist { results }))
}

#[derive(Serialize, ToSchema)]
pub struct LiveRecordings {
    /// Sessions that are being recorded, or were a moment ago.
    count: u64,
}

/// Counts the recordings that go on now, without those that were deleted.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/live",
    operation_id = "countLiveRecordings", tag = "session_recordings",
    params(("team_id" = i64, Path)),
    responses((status = 200, body = LiveRecordings), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn live(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
) -> Result<Json<LiveRecordings>, ApiError> {
    #[derive(Deserialize)]
    struct Row {
        session_id: String,
    }
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    // The table is found by the start of its blocks, and a block holds minutes at most.
    let query = context.clickhouse_read.statement(
        "SELECT DISTINCT session_id FROM replay_blocks \
         WHERE team_id = {team:Int64} AND first_timestamp >= now() - INTERVAL 1 HOUR \
         AND last_timestamp >= now() - INTERVAL 5 MINUTE",
    );
    let rows: Vec<Row> = super::rows(query.param("team", team)).await?;
    let live: BTreeSet<String> = rows.into_iter().map(|row| row.session_id).collect();
    let all = live.len();
    // A browser goes on sending what was deleted, until it is told.
    let deleted = store::deleted(&context, &Sessions::from([(team, live)])).await?;
    let deleted = deleted.get(&team).map_or(0, BTreeSet::len);
    Ok(Json(LiveRecordings {
        count: all.saturating_sub(deleted) as u64,
    }))
}

/// What a session was made with. All of it is on each event that a browser or an app sends.
const PROPERTIES: [&str; 35] = [
    "$browser",
    "$browser_version",
    "$browser_language",
    "$os",
    "$os_version",
    "$os_name",
    "$device_type",
    "$device",
    "$device_name",
    "$device_manufacturer",
    "$device_model",
    "$app_name",
    "$app_version",
    "$app_build",
    "$screen_width",
    "$screen_height",
    "$viewport_width",
    "$viewport_height",
    "$geoip_country_code",
    "$geoip_country_name",
    "$geoip_city_name",
    "$geoip_subdivision_1_name",
    "$geoip_time_zone",
    "$timezone",
    "$referrer",
    "$referring_domain",
    "$lib",
    "$lib_version",
    "$session_entry_url",
    "$session_entry_referrer",
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_term",
    "utm_content",
];
/// The first events of a session. One from a server can be among them, which has none of that.
const LOOKED_AT: u32 = 10;
const MAX_LISTED: usize = 100;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct Listed {
    /// JSON list of 1 to 100 recordings.
    session_ids: String,
}

#[derive(Serialize, ToSchema)]
pub struct RecordingProperties {
    /// By the id of the recording: browser, system, device, place and where the visit came
    /// from, as in the properties of its first events. Missing ones are left out.
    #[schema(value_type = Object)]
    results: BTreeMap<String, BTreeMap<&'static str, Value>>,
}

/// What some sessions were made with.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/properties",
    operation_id = "listRecordingProperties", tag = "session_recordings",
    params(("team_id" = i64, Path), Listed),
    responses((status = 200, body = RecordingProperties), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn properties(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    listed: Result<Query<Listed>, QueryRejection>,
) -> Result<Json<RecordingProperties>, ApiError> {
    #[derive(Deserialize)]
    struct Times {
        first_ms: i64,
        last_ms: i64,
    }
    #[derive(Deserialize)]
    struct Row {
        session: String,
        found: Vec<String>,
    }
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    let Query(listed) = listed.map_err(|error| ApiError::Invalid {
        code: "invalid_input",
        detail: error.body_text(),
        attr: None,
    })?;
    let ids: Vec<String> = serde_json::from_str(&listed.session_ids)
        .map_err(|_| ApiError::invalid("session_ids", "This is not a JSON list of texts."))?;
    let ids = read_ids("session_ids", ids, MAX_LISTED)?;
    let ids = playable(&context, team, &ids).await?;
    let mut results = BTreeMap::new();
    if ids.is_empty() {
        return Ok(Json(RecordingProperties { results }));
    }
    let times = context.clickhouse_read.statement(
        "SELECT toUnixTimestamp64Milli(min(first_timestamp)) AS first_ms, \
         toUnixTimestamp64Milli(max(last_timestamp)) AS last_ms FROM replay_blocks \
         WHERE team_id = {team:Int64} AND session_id IN {ids:Array(String)}",
    );
    let times = times
        .param("team", team)
        .param_array("ids", &ids)
        .setting("output_format_json_quote_64bit_integers", 0);
    let times: Vec<Times> = super::rows(times).await?;
    let times = times.first().ok_or(ApiError::NotFound)?;
    // First which events they are, since only their properties are large.
    let query = context.clickhouse_read.statement(format!(
        "SELECT session_id AS session, \
         arrayMap(name -> left(JSONExtractRaw(properties, name), 1000), {{names:Array(String)}}) \
             AS found \
         FROM events WHERE team_id = {{team:Int64}} \
         AND timestamp >= fromUnixTimestamp64Milli({{from:Int64}}, 'UTC') \
         AND timestamp <= fromUnixTimestamp64Milli({{to:Int64}}, 'UTC') \
         AND session_id IN {{ids:Array(String)}} \
         AND (session_id, timestamp, uuid) IN ( \
             SELECT session_id, timestamp, uuid FROM events WHERE team_id = {{team:Int64}} \
             AND timestamp >= fromUnixTimestamp64Milli({{from:Int64}}, 'UTC') \
             AND timestamp <= fromUnixTimestamp64Milli({{to:Int64}}, 'UTC') \
             AND session_id IN {{ids:Array(String)}} \
             ORDER BY session_id, timestamp, uuid LIMIT {LOOKED_AT} BY session_id) \
         ORDER BY session_id, timestamp, uuid"
    ));
    // The first event can be a moment older than the recording.
    let query = query
        .param("team", team)
        .param("from", times.first_ms - 3_600_000)
        .param("to", times.last_ms + 3_600_000)
        .param_array("ids", &ids)
        .param_array("names", PROPERTIES)
        .setting("max_memory_usage", 1_u64 << 30)
        .timeout(std::time::Duration::from_secs(30));
    let rows: Vec<Row> = super::rows(query).await?;
    for Row { session, found } in rows {
        let known: &mut BTreeMap<&'static str, Value> = results.entry(session).or_default();
        for (name, raw) in PROPERTIES.into_iter().zip(found) {
            // Cut texts are no JSON any more, and nobody needs them.
            let value: Value = serde_json::from_str(&raw).unwrap_or_default();
            if value.is_string() || value.is_number() || value.is_boolean() {
                known.entry(name).or_insert(value);
            }
        }
    }
    Ok(Json(RecordingProperties { results }))
}
