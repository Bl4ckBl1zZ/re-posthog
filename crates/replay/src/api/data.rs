//! The events of a recording, for the player.

use std::collections::HashSet;
use std::io::{Cursor, Read};
use std::sync::Arc;

use app_core::blob::{BlobError, BlobStore};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use axum::Json;
use axum::body::Body;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use chrono::DateTime;
use futures::stream::{self, BoxStream, StreamExt, TryStreamExt};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{READ, check_not_deleted, query_failed};
use crate::metrics::{COUNTERS, add};

const MAX_BLOCKS: u32 = 10_000;
/// Blocks next to each other in a file are read together, up to this size.
const MAX_READ: u64 = 1024 * 1024;
/// Reads that wait in memory for one request.
const READS_AHEAD: usize = 3;
const PIECE: usize = 128 * 1024;
/// Requests to the store, to see which files are there.
const CHECKS_AT_ONCE: usize = 32;

#[derive(Debug, Deserialize)]
struct Row {
    block_id: Uuid,
    window_id: String,
    first_ms: i64,
    last_ms: i64,
    event_count: u32,
    location: String,
    offset: u64,
    length: u64,
}

#[derive(Default)]
struct Selection {
    /// Milliseconds, for the first event of a block.
    start: Option<i64>,
    end: Option<i64>,
    after: Option<(i64, Uuid)>,
    limit: Option<u32>,
}

async fn read_rows(
    context: &Context,
    team: TeamId,
    session_id: &str,
    selection: &Selection,
) -> Result<Vec<Row>, ApiError> {
    check_not_deleted(context, team, session_id).await?;
    let mut sql = String::from(
        "SELECT block_id, window_id, toUnixTimestamp64Milli(first_timestamp) AS first_ms, \
         toUnixTimestamp64Milli(last_timestamp) AS last_ms, event_count, location, offset, length \
         FROM replay_blocks FINAL WHERE team_id = {team:Int64} AND session_id = {session:String}",
    );
    let conditions = [
        (selection.start.is_some(), "first_ms >= {start:Int64}"),
        (selection.end.is_some(), "first_ms < {end:Int64}"),
        (
            selection.after.is_some(),
            "(first_ms, block_id) > ({after:Int64}, {after_id:UUID})",
        ),
    ];
    for (_, condition) in conditions.iter().filter(|(wanted, _)| *wanted) {
        sql.push_str(" AND ");
        sql.push_str(condition);
    }
    sql.push_str(" ORDER BY first_ms, block_id");
    if let Some(limit) = selection.limit {
        sql.push_str(&format!(" LIMIT {limit}"));
    }
    let mut query = context
        .clickhouse_read
        .statement(sql)
        .param("team", team)
        .param("session", session_id);
    if let Some(start) = selection.start {
        query = query.param("start", start);
    }
    if let Some(end) = selection.end {
        query = query.param("end", end);
    }
    if let Some((time, id)) = selection.after {
        query = query.param("after", time).param("after_id", id);
    }
    let query = query
        .setting("output_format_json_quote_64bit_integers", 0)
        .max_answer(super::MAX_ANSWER);
    query.rows().await.map_err(query_failed)
}

/// Events of one window that were uploaded together.
#[derive(Serialize, ToSchema)]
pub struct BlockInfo {
    id: Uuid,
    window_id: String,
    first_timestamp: DateTime<chrono::Utc>,
    last_timestamp: DateTime<chrono::Utc>,
    event_count: u32,
    /// Compressed size in bytes.
    size: u64,
    /// The file with these events is lost. `/snapshots` leaves them out.
    is_missing: bool,
}

#[derive(Serialize, ToSchema)]
pub struct BlockList {
    /// By the time of their first event. Blocks can overlap.
    results: Vec<BlockInfo>,
    /// Pass it as `after` for the next page.
    next: Option<String>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BlockPage {
    /// 1 to 10,000, which is also the default.
    limit: Option<u32>,
    /// `next` of the page before.
    after: Option<String>,
}

/// The blocks of a recording, to plan what to load.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/{session_id}/blocks",
    operation_id = "listRecordingBlocks", tag = "session_recordings",
    params(("team_id" = i64, Path), ("session_id" = String, Path), BlockPage),
    responses((status = 200, body = BlockList), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn blocks(
    State(context): State<Context>,
    Path((team, session_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
    page: Result<Query<BlockPage>, QueryRejection>,
) -> Result<Json<BlockList>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    list_blocks(&context, team, &session_id, page).await
}

pub async fn list_blocks(
    context: &Context,
    team: TeamId,
    session_id: &str,
    page: Result<Query<BlockPage>, QueryRejection>,
) -> Result<Json<BlockList>, ApiError> {
    let Query(page) = page.map_err(|error| ApiError::invalid("limit", error.body_text()))?;
    let limit = page.limit.unwrap_or(MAX_BLOCKS);
    if !(1..=MAX_BLOCKS).contains(&limit) {
        return Err(ApiError::invalid(
            "limit",
            format!("Use 1 to {MAX_BLOCKS}."),
        ));
    }
    let after = page.after.map(|after| {
        let parts = after.split_once(':');
        let parts = parts.and_then(|(time, id)| Some((time.parse().ok()?, id.parse().ok()?)));
        parts.ok_or_else(|| ApiError::invalid("after", "Use `next` of the page before."))
    });
    let selection = Selection {
        after: after.transpose()?,
        limit: Some(limit + 1),
        ..Selection::default()
    };
    let mut rows = read_rows(context, team, session_id, &selection).await?;
    if rows.is_empty() && selection.after.is_none() {
        return Err(ApiError::NotFound);
    }
    let has_more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let last = rows.last().filter(|_| has_more);
    let next = last.map(|row| format!("{}:{}", row.first_ms, row.block_id));
    let time = |milliseconds| DateTime::from_timestamp_millis(milliseconds).unwrap_or_default();
    let missing = missing_files(context, &rows).await?;
    let results = rows.into_iter().map(|row| BlockInfo {
        is_missing: missing.contains(&row.location),
        id: row.block_id,
        window_id: row.window_id,
        first_timestamp: time(row.first_ms),
        last_timestamp: time(row.last_ms),
        event_count: row.event_count,
        size: row.length,
    });
    let results = results.collect();
    Ok(Json(BlockList { results, next }))
}

async fn missing_files(context: &Context, rows: &[Row]) -> Result<HashSet<String>, ApiError> {
    let locations: HashSet<&str> = rows.iter().map(|row| row.location.as_str()).collect();
    let locations: Vec<String> = locations.into_iter().map(str::to_owned).collect();
    let check = |location: String| async move {
        match context.blobs.get(&location, 0..0).await {
            Ok(_) => Ok(None),
            Err(BlobError::NotFound) => Ok(Some(location)),
            Err(error) => Err(ApiError::internal(error)),
        }
    };
    let checks = stream::iter(locations)
        .map(check)
        .buffer_unordered(CHECKS_AT_ONCE);
    checks
        .try_filter_map(async |missing| Ok(missing))
        .try_collect()
        .await
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Times {
    /// Only blocks whose first event is at this time or later, in milliseconds.
    start: Option<i64>,
    /// Only blocks whose first event is before this time.
    end: Option<i64>,
}

/// The events of a recording, or of the blocks that start in a time range.
///
/// One line for each event: `["<window id>", <rrweb event>]`. Sort them by `timestamp`:
/// blocks can overlap. Some events hold parts that the SDK compressed (`cv`). To load a
/// recording in pieces, use ranges that share their borders: each block is in one of
/// them. Blocks whose file is lost are left out; the list of blocks names them.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/{session_id}/snapshots",
    operation_id = "getRecordingSnapshots", tag = "session_recordings",
    params(("team_id" = i64, Path), ("session_id" = String, Path), Times),
    responses((status = 200, body = String, content_type = "application/x-ndjson"),
        (status = 400, body = ErrorBody), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn snapshots(
    State(context): State<Context>,
    Path((team, session_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
    times: Result<Query<Times>, QueryRejection>,
) -> Result<Response, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    play(&context, team, &session_id, &headers, times).await
}

pub async fn play(
    context: &Context,
    team: TeamId,
    session_id: &str,
    headers: &HeaderMap,
    times: Result<Query<Times>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(times) = times.map_err(|error| ApiError::invalid("start", error.body_text()))?;
    let selection = Selection {
        start: times.start,
        end: times.end,
        ..Selection::default()
    };
    let rows = read_rows(context, team, session_id, &selection).await?;
    if rows.is_empty() && times.start.is_none() && times.end.is_none() {
        return Err(ApiError::NotFound);
    }
    let pass_on = accepts_zstd(headers);
    let mut chunks = read_chunks(context.blobs.clone(), join(rows));
    if !pass_on {
        chunks = chunks.map_ok(decompress).try_flatten().boxed();
    }
    // Before the status is sent. A later error breaks the connection off, so that the
    // browser does not take a part for the whole.
    let first = chunks
        .next()
        .await
        .transpose()
        .map_err(ApiError::internal)?;
    let body = stream::iter(first.map(Ok)).chain(chunks);
    let mut response = Body::from_stream(body).into_response();
    let headers = response.headers_mut();
    let mut set = |name, value| headers.insert(name, HeaderValue::from_static(value));
    set(header::CONTENT_TYPE, "application/x-ndjson");
    set(header::VARY, "accept-encoding");
    set(header::CACHE_CONTROL, "private, no-store");
    if pass_on {
        set(header::CONTENT_ENCODING, "zstd");
    }
    Ok(response)
}

fn accepts_zstd(headers: &HeaderMap) -> bool {
    let values = headers.get_all(header::ACCEPT_ENCODING);
    let values = values.iter().filter_map(|value| value.to_str().ok());
    values.flat_map(|value| value.split(',')).any(|part| {
        let (name, quality) = part.split_once(';').unwrap_or((part, ""));
        let quality = quality.trim().strip_prefix("q=");
        let refused = quality.is_some_and(|q| q.trim().parse() == Ok(0.0));
        name.trim().eq_ignore_ascii_case("zstd") && !refused
    })
}

struct Piece {
    location: String,
    start: u64,
    end: u64,
}

fn join(rows: Vec<Row>) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = vec![];
    for row in rows {
        let end = row.offset + row.length;
        if let Some(last) = pieces.last_mut() {
            let follows = last.location == row.location && last.end == row.offset;
            if follows && end - last.start <= MAX_READ {
                last.end = end;
                continue;
            }
        }
        pieces.push(Piece {
            location: row.location,
            start: row.offset,
            end,
        });
    }
    pieces
}

type Chunks = BoxStream<'static, anyhow::Result<Bytes>>;

fn read_chunks(blobs: Arc<dyn BlobStore>, pieces: Vec<Piece>) -> Chunks {
    let read = move |piece: Piece| {
        let blobs = blobs.clone();
        async move {
            let data = blobs.get(&piece.location, piece.start..piece.end).await;
            match data {
                // The rest can still be watched. A piece is never in two files.
                Err(BlobError::NotFound) => {
                    tracing::error!(file = piece.location, "a file of a recording is missing");
                    add(&COUNTERS.files_missing, 1);
                    Ok(None)
                }
                Err(error) => {
                    tracing::error!(file = piece.location, %error, "cannot read a recording");
                    Err(error.into())
                }
                Ok(data) => Ok(Some(data)),
            }
        }
    };
    let chunks = stream::iter(pieces).map(read).buffered(READS_AHEAD);
    chunks.try_filter_map(async |data| Ok(data)).boxed()
}

/// In small pieces, since the text can be 100 times larger.
fn decompress(data: Bytes) -> Chunks {
    let decoder = zstd::stream::read::Decoder::with_buffer(Cursor::new(data));
    let stream = stream::once(async { decoder }).map_err(anyhow::Error::from);
    let pieces = stream.map_ok(|decoder| {
        stream::try_unfold(decoder, |mut decoder| async move {
            let mut piece = Vec::with_capacity(PIECE);
            decoder
                .by_ref()
                .take(PIECE as u64)
                .read_to_end(&mut piece)?;
            anyhow::Ok((!piece.is_empty()).then(|| (Bytes::from(piece), decoder)))
        })
    });
    pieces.try_flatten().boxed()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings() {
        let accepts = |value: &str| {
            let value = HeaderValue::from_str(value).unwrap();
            accepts_zstd(&HeaderMap::from_iter([(header::ACCEPT_ENCODING, value)]))
        };
        assert!(accepts("gzip, deflate, br, zstd") && accepts("ZSTD;q=0.5"));
        assert!(!accepts("gzip, zstd;q=0") && !accepts("*") && !accepts("zstd;q=0.0, br"));
        assert!(!accepts_zstd(&HeaderMap::new()));
    }

    #[test]
    fn neighbours_are_read_together() {
        let row = |location: &str, offset, length| Row {
            block_id: Uuid::nil(),
            window_id: String::new(),
            first_ms: 0,
            last_ms: 0,
            event_count: 1,
            location: location.into(),
            offset,
            length,
        };
        let rows = vec![
            row("a", 5, 5),
            row("a", 10, 1),
            row("a", 12, 1),
            row("b", 13, MAX_READ),
            row("b", 13 + MAX_READ, 1),
        ];
        let pieces = join(rows);
        let pieces: Vec<_> = pieces
            .iter()
            .map(|p| (p.location.as_str(), p.start, p.end))
            .collect();
        assert_eq!(
            pieces,
            [
                ("a", 5, 11),
                ("a", 12, 13),
                ("b", 13, 13 + MAX_READ),
                ("b", 13 + MAX_READ, 14 + MAX_READ)
            ]
        );
    }

    #[tokio::test]
    async fn frames_in_a_row_are_one_text() {
        let text = "é\0x".repeat(200_000);
        let mut frames = zstd::encode_all(text.as_bytes(), 3).unwrap();
        frames.extend(zstd::encode_all(&b"end"[..], 3).unwrap());
        let pieces: Vec<Bytes> = decompress(frames.clone().into())
            .try_collect()
            .await
            .unwrap();
        assert!(pieces.len() > 5 && pieces.iter().all(|piece| piece.len() <= PIECE));
        assert_eq!(pieces.concat(), format!("{text}end").into_bytes());
        frames.truncate(frames.len() - 2);
        let cut: anyhow::Result<Vec<Bytes>> = decompress(frames.into()).try_collect().await;
        assert!(cut.is_err());
    }
}
