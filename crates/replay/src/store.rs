//! Files with recordings, and the rows in ClickHouse that point into them.
//!
//! The rows are the truth. A file is written before its rows and deleted after
//! them, so a row never points to nothing. Every attempt writes a file with a new
//! name, and [`clean_files`](crate::jobs) deletes files that no row refers to once
//! they are a day old. A row can only appear within [`FILE_USABLE`] of its file, so
//! that never hits a file that is still being written or indexed.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use app_core::clickhouse::{self, ClickHouse};
use app_core::context::Context;
use app_core::ids::TeamId;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zstd::zstd_safe::CParameter;

use crate::metrics::{COUNTERS, add};
use crate::rrweb::{ConsoleLog, Figures};
use crate::steps;

pub const FILE_PREFIX: &str = "replay/";

/// After this time, an attempt to add rows starts again with a new file.
const FILE_USABLE: Duration = Duration::from_secs(3600);

/// Session ids have up to 70 characters, and parameters have to fit in a URL.
pub const IDS_PER_QUERY: usize = 500;

/// See the measurement `levels` in `tests/sizes.rs`.
const COMPRESSION_LEVEL: i32 = 9;

/// Compresses blocks. Each is a zstd frame of its own, and frames in a row are also
/// valid zstd, so browsers can get them as they are. They refuse windows over 8 MB;
/// this level uses 4 MB.
pub struct Compressor(zstd::bulk::Compressor<'static>);

impl Compressor {
    pub fn new() -> std::io::Result<Self> {
        let mut compressor = zstd::bulk::Compressor::new(COMPRESSION_LEVEL)?;
        // Finds damaged files.
        compressor.set_parameter(CParameter::ChecksumFlag(true))?;
        Ok(Self(compressor))
    }

    pub fn compress(&mut self, lines: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut data = self.0.compress(lines)?;
        data.shrink_to_fit();
        Ok(data)
    }
}

/// One upload of one window.
#[derive(Debug, Clone)]
pub struct Block {
    pub team_id: TeamId,
    pub session_id: String,
    pub block_id: Uuid,
    pub window_id: String,
    pub distinct_id: String,
    /// Milliseconds.
    pub first_timestamp: i64,
    pub last_timestamp: i64,
    pub figures: Figures,
    pub first_url: String,
    pub snapshot_source: String,
    pub expires_at: DateTime<Utc>,
    /// Of two blocks with the same id, the one with the higher version counts.
    pub version: u64,
    /// Compressed.
    pub data: Vec<u8>,
    pub console_logs: Vec<ConsoleLog>,
}

/// ClickHouse's `DateTime` ends in 2106.
pub fn limit_expiry(seconds: i64) -> DateTime<Utc> {
    let seconds = seconds.clamp(0, i64::from(u32::MAX));
    DateTime::from_timestamp(seconds, 0).unwrap_or_default()
}

#[derive(Serialize)]
struct BlockRow<'a> {
    team_id: TeamId,
    session_id: &'a str,
    block_id: Uuid,
    window_id: &'a str,
    distinct_id: &'a str,
    first_timestamp: String,
    last_timestamp: String,
    location: &'a str,
    offset: u64,
    length: u64,
    event_count: u32,
    click_count: u32,
    keypress_count: u32,
    mouse_activity_count: u32,
    console_log_count: u32,
    console_warn_count: u32,
    console_error_count: u32,
    active_milliseconds: u64,
    first_url: &'a str,
    snapshot_source: &'a str,
    expires_at: i64,
    version: u64,
    is_deleted: u8,
}

#[derive(Serialize)]
struct LogRow<'a> {
    team_id: TeamId,
    session_id: &'a str,
    timestamp: String,
    level: &'a str,
    message: &'a str,
    expires_at: i64,
}

fn time(milliseconds: i64) -> String {
    let time = DateTime::from_timestamp_millis(milliseconds).unwrap_or_default();
    time.format("%Y-%m-%d %H:%M:%S%.3f").to_string()
}

/// Blocks on their way into storage. If [`run`](Self::run) fails or is dropped, it
/// can be called again.
pub struct Write {
    blocks: Vec<Block>,
    /// Where each block is in the file.
    offsets: Vec<u64>,
    body: Bytes,
    token: Option<String>,
    file: Option<(String, DateTime<Utc>)>,
}

impl Write {
    /// With a token, ClickHouse ignores the rows if it already has those of an
    /// earlier attempt.
    pub fn new(mut blocks: Vec<Block>, token: Option<String>) -> Self {
        // Then what a player reads together is one piece of the file.
        blocks.sort_by(|a, b| {
            let key = |block: &Block| (block.team_id, block.first_timestamp, block.block_id);
            (a.team_id, &a.session_id, key(a)).cmp(&(b.team_id, &b.session_id, key(b)))
        });
        let size = blocks.iter().map(|block| block.data.len()).sum();
        let (mut body, mut offsets) = (Vec::with_capacity(size), vec![]);
        for block in &mut blocks {
            offsets.push(body.len() as u64);
            body.extend(std::mem::take(&mut block.data));
        }
        offsets.push(body.len() as u64);
        Self {
            blocks,
            offsets,
            body: body.into(),
            token,
            file: None,
        }
    }

    pub async fn run(&mut self, context: &Context) -> anyhow::Result<()> {
        if self.blocks.is_empty() {
            return Ok(());
        }
        // The same clock as the one that finds old files.
        let usable = |written: DateTime<Utc>| {
            let age = (Utc::now() - written).to_std();
            age.is_ok_and(|age| age < FILE_USABLE)
        };
        let file = self.file.as_ref().filter(|(_, written)| usable(*written));
        let key = if let Some((key, _)) = file {
            key.clone()
        } else {
            let now = Utc::now();
            let key = format!("{FILE_PREFIX}{}/{}", now.format("%Y-%m-%d"), Uuid::now_v7());
            steps::reached("before the file").await;
            context.blobs.put(&key, self.body.clone()).await?;
            anyhow::ensure!(usable(now), "writing a file took too long");
            add(&COUNTERS.files, 1);
            add(&COUNTERS.stored_bytes, self.body.len());
            self.file = Some((key.clone(), now));
            key
        };
        steps::reached("after the file").await;
        self.insert(context, "replay_blocks", self.block_rows(&key)?)
            .await?;
        steps::reached("after the blocks").await;
        self.insert(context, "replay_console_logs", self.log_rows()?)
            .await?;
        steps::reached("after the console logs").await;
        Ok(())
    }

    async fn insert(&self, context: &Context, table: &str, rows: Vec<u8>) -> anyhow::Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let sql = format!("INSERT INTO {table} FORMAT JSONEachRow");
        let mut insert = context.clickhouse.statement(sql);
        // One block of rows, also if there are many.
        insert = insert.setting("input_format_parallel_parsing", 0);
        if self.token.is_none() {
            insert = insert.setting("insert_deduplicate", 0);
        }
        insert.insert(rows.into(), self.token.as_deref()).await?;
        Ok(())
    }

    fn block_rows(&self, location: &str) -> serde_json::Result<Vec<u8>> {
        let mut rows = vec![];
        for (block, range) in self.blocks.iter().zip(self.offsets.windows(2)) {
            let figures = &block.figures;
            let row = BlockRow {
                team_id: block.team_id,
                session_id: &block.session_id,
                block_id: block.block_id,
                window_id: &block.window_id,
                distinct_id: &block.distinct_id,
                first_timestamp: time(block.first_timestamp),
                last_timestamp: time(block.last_timestamp),
                location,
                offset: range[0],
                length: range[1] - range[0],
                event_count: figures.event_count,
                click_count: figures.click_count,
                keypress_count: figures.keypress_count,
                mouse_activity_count: figures.mouse_activity_count,
                console_log_count: figures.console_log_count,
                console_warn_count: figures.console_warn_count,
                console_error_count: figures.console_error_count,
                active_milliseconds: figures.active_milliseconds,
                first_url: &block.first_url,
                snapshot_source: &block.snapshot_source,
                expires_at: block.expires_at.timestamp(),
                version: block.version,
                is_deleted: 0,
            };
            serde_json::to_writer(&mut rows, &row)?;
            rows.push(b'\n');
        }
        Ok(rows)
    }

    fn log_rows(&self) -> serde_json::Result<Vec<u8>> {
        let mut rows = vec![];
        for block in &self.blocks {
            for log in &block.console_logs {
                let row = LogRow {
                    team_id: block.team_id,
                    session_id: &block.session_id,
                    timestamp: time(log.timestamp),
                    level: log.level,
                    message: &log.message,
                    expires_at: block.expires_at.timestamp(),
                };
                serde_json::to_writer(&mut rows, &row)?;
                rows.push(b'\n');
            }
        }
        Ok(rows)
    }
}

/// Recordings by team.
pub type Sessions = BTreeMap<TeamId, BTreeSet<String>>;

/// Those of `sessions` that someone deleted.
pub async fn deleted(context: &Context, sessions: &Sessions) -> sqlx::Result<Sessions> {
    let mut found = Sessions::new();
    for (team, ids) in sessions {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT session_id FROM recording_deletions \
             WHERE team_id = $1 AND session_id = ANY($2)",
        )
        .bind(team)
        .bind(ids)
        .fetch_all(&context.postgres)
        .await?;
        if !rows.is_empty() {
            found.insert(*team, rows.into_iter().collect());
        }
    }
    Ok(found)
}

/// Removes rows that were added while their recording was being deleted. Whoever
/// adds rows calls this afterwards. Whoever deletes notes that in Postgres first and
/// removes the rows then. So one of the two always sees the other.
pub async fn remove_deleted(context: &Context, sessions: &Sessions) -> anyhow::Result<()> {
    for (team, ids) in deleted(context, sessions).await? {
        let ids: Vec<String> = ids.into_iter().collect();
        remove_rows(&context.clickhouse, team, &ids, None).await?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Count {
    rows: u64,
}

/// Removes all rows of recordings, or only those that have expired at a time. The
/// files stay until nothing refers to them.
pub async fn remove_rows(
    clickhouse: &ClickHouse,
    team: TeamId,
    sessions: &[String],
    expired_at: Option<i64>,
) -> Result<(), clickhouse::Error> {
    let expired = match expired_at {
        Some(_) => " AND expires_at <= toDateTime({now:Int64}, 'UTC')",
        None => "",
    };
    let condition =
        format!("team_id = {{team:Int64}} AND session_id IN {{sessions:Array(String)}}{expired}");
    for ids in sessions.chunks(IDS_PER_QUERY) {
        for table in ["replay_console_logs", "replay_blocks"] {
            let statement = |sql: String| {
                let statement = clickhouse.statement(sql);
                let statement = statement.param("team", team).param_array("sessions", ids);
                match expired_at {
                    Some(now) => statement.param("now", now),
                    None => statement,
                }
            };
            // A delete rewrites parts, also if there is nothing to delete.
            let count = format!("SELECT count() AS rows FROM {table} WHERE {condition}");
            let count: Vec<Count> = statement(count).rows().await?;
            if count.iter().all(|count| count.rows == 0) {
                continue;
            }
            let delete = statement(format!("DELETE FROM {table} WHERE {condition}"));
            let delete = delete.setting("lightweight_deletes_sync", 1);
            delete.timeout(Duration::from_secs(600)).execute().await?;
        }
    }
    Ok(())
}
