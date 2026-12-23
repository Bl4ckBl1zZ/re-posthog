//! Files with recordings, and the rows in ClickHouse that point into them.
//!
//! A file is written before its rows and changed only after they are gone, so a row
//! never points to nothing. Every attempt writes a file with a new name, and rows
//! only appear within [`FILE_USABLE`] of it.
//!
//! Whoever removes rows notes the files first, in `recording_files`. A day later
//! [`files`](crate::files) erases what those rows pointed to. A file without rows and
//! without a note is suspicious: see there.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use app_core::clickhouse;
use app_core::context::Context;
use app_core::ids::TeamId;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zstd::zstd_safe::CParameter;

use crate::files::Used;
use crate::metrics::{COUNTERS, add};
use crate::rrweb::{ConsoleLog, Figures};
use crate::steps;

pub const FILE_PREFIX: &str = "replay/";

/// After this time, an attempt to add rows starts again with a new file.
const FILE_USABLE: Duration = Duration::from_secs(3600);

/// Session ids have up to 70 characters, and parameters have to fit in a URL.
pub const IDS_PER_QUERY: usize = 500;

/// PostHog's rule for ids of recordings. Longer ones could make parameters too large,
/// and then nothing would go on.
pub fn is_session_id(id: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
    (1..=70).contains(&id.len()) && id.bytes().all(allowed)
}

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
    /// The file of an earlier attempt, and when it was begun.
    pub file: Option<(String, DateTime<Utc>)>,
}

impl Write {
    /// With a token, ClickHouse ignores the rows if it already has those of an
    /// earlier attempt.
    pub fn new(mut blocks: Vec<Block>, token: Option<String>) -> Self {
        // Then what a player reads together is one piece of the file.
        blocks.sort_by(|a, b| {
            // In the order in which ClickHouse sorts UUIDs: by the second half.
            let id = |block: &Block| {
                let (first, second) = block.block_id.as_u64_pair();
                (second, first)
            };
            let key = |block: &Block| (block.first_timestamp, id(block));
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
        // First the logs: where the blocks are stored, nothing is added again.
        self.insert(context, "replay_console_logs", self.log_rows()?)
            .await?;
        steps::reached("after the console logs").await;
        self.insert(context, "replay_blocks", self.block_rows(&key)?)
            .await?;
        steps::reached("after the blocks").await;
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
        remove_rows(context, team, &ids, None).await?;
    }
    Ok(())
}

/// A block in ClickHouse.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId {
    pub team_id: TeamId,
    pub session_id: String,
    pub block_id: Uuid,
}

/// Which of the blocks are stored, where, and if they came from an import.
pub async fn stored_blocks(
    context: &Context,
    blocks: impl IntoIterator<Item = BlockId>,
) -> Result<BTreeMap<BlockId, Vec<Stored>>, clickhouse::Error> {
    #[derive(Deserialize)]
    struct Row {
        session_id: String,
        block_id: Uuid,
        location: String,
        version: u64,
    }
    let mut teams: BTreeMap<TeamId, Vec<BlockId>> = BTreeMap::new();
    for block in blocks {
        teams.entry(block.team_id).or_default().push(block);
    }
    let mut found: BTreeMap<BlockId, Vec<Stored>> = BTreeMap::new();
    for (team_id, blocks) in teams {
        // Two lists have to fit in one request.
        for blocks in blocks.chunks(IDS_PER_QUERY / 2) {
            let sessions: BTreeSet<_> = blocks.iter().map(|block| &block.session_id).collect();
            let ids = blocks.iter().map(|block| block.block_id.to_string());
            let rows = context.clickhouse.statement(
                "SELECT DISTINCT session_id, block_id, location, version FROM replay_blocks \
                 WHERE team_id = {team:Int64} AND session_id IN {sessions:Array(String)} \
                 AND block_id IN {ids:Array(UUID)}",
            );
            let rows = rows
                .param("team", team_id)
                .param_array("sessions", sessions);
            let rows = rows.setting("output_format_json_quote_64bit_integers", 0);
            let rows: Vec<Row> = rows.param_array("ids", ids).rows().await?;
            for row in rows {
                let id = BlockId {
                    team_id,
                    session_id: row.session_id,
                    block_id: row.block_id,
                };
                found.entry(id).or_default().push(Stored {
                    location: row.location,
                    is_import: row.version == 0,
                });
            }
        }
    }
    Ok(found)
}

pub struct Stored {
    pub location: String,
    pub is_import: bool,
}

/// Selects rows of some files, without those that a later copy replaced.
fn rows_in_files(columns: &str, locations: &str) -> String {
    // The recordings keep `FINAL` from reading the whole table.
    format!(
        "SELECT {columns} FROM replay_blocks FINAL WHERE location IN {locations} \
         AND (team_id, session_id) IN \
         (SELECT team_id, session_id FROM replay_blocks WHERE location IN {locations})"
    )
}

/// The parts of the files that rows point to.
pub async fn used_ranges(context: &Context, locations: Vec<String>) -> anyhow::Result<Used> {
    #[derive(Deserialize)]
    struct Row {
        location: String,
        offset: usize,
        length: usize,
    }
    let mut used = Used::new();
    if locations.is_empty() {
        return Ok(used);
    }
    let sql = rows_in_files("location, offset, length", "{locations:Array(String)}");
    let rows = context.clickhouse.statement(sql);
    let rows = rows
        .param_array("locations", locations)
        .setting("output_format_json_quote_64bit_integers", 0)
        .timeout(Duration::from_secs(600));
    for row in rows.rows::<Row>().await? {
        let range = row.offset..row.offset + row.length;
        used.entry(row.location).or_default().push(range);
    }
    Ok(used)
}

#[derive(Deserialize)]
struct FileRow {
    location: String,
    rows_left: i64,
}

/// Remembers that something in these files is no longer needed.
async fn note(context: &Context, files: Vec<FileRow>) -> sqlx::Result<()> {
    let locations: Vec<&str> = files.iter().map(|file| file.location.as_str()).collect();
    let rows_left: Vec<i64> = files.iter().map(|file| file.rows_left).collect();
    // A file with missing rows stays one. In order, against deadlocks.
    sqlx::query(
        "INSERT INTO recording_files (location, reason, rows_left) \
         SELECT location, 'removed', rows_left \
         FROM unnest($1::text[], $2::bigint[]) AS new (location, rows_left) ORDER BY location \
         ON CONFLICT (location) DO UPDATE SET changed_at = now(), rows_left = excluded.rows_left",
    )
    .bind(locations)
    .bind(rows_left)
    .execute(&context.postgres)
    .await?;
    Ok(())
}

/// Notes files in which blocks are replaced by a copy in another file, or will be: the
/// number is that of the blocks to come.
pub async fn note_replaced(
    context: &Context,
    files: BTreeMap<String, usize>,
) -> anyhow::Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let _alone = lock_removal(context).await?;
    let files: Vec<(String, usize)> = files.into_iter().collect();
    for files in files.chunks(IDS_PER_QUERY / 2) {
        let locations = files.iter().map(|(location, _)| location.clone()).collect();
        let used = used_ranges(context, locations).await?;
        let rows = files.iter().map(|(location, replaced)| FileRow {
            location: location.clone(),
            rows_left: used
                .get(location)
                .map_or(0, |used| used.len().saturating_sub(*replaced) as i64),
        });
        note(context, rows.collect()).await?;
    }
    Ok(())
}

/// Until the transaction ends, nobody else removes rows. Otherwise two at the same time
/// would each count the rows of the other as left.
pub async fn lock_removal(
    context: &Context,
) -> sqlx::Result<sqlx::Transaction<'static, sqlx::Postgres>> {
    let mut transaction = context.postgres.begin().await?;
    // Tests do not share files, so each process has its own lock. With one for all they
    // take minutes.
    let owner = if cfg!(test) { std::process::id() } else { 0 };
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('replay removal', $1))")
        .bind(i64::from(owner))
        .execute(&mut *transaction)
        .await?;
    Ok(transaction)
}

/// Removes all rows of recordings, or only those that have expired at a time. Can be
/// repeated after it failed or was dropped.
pub async fn remove_rows(
    context: &Context,
    team: TeamId,
    sessions: &[String],
    expired_at: Option<i64>,
) -> anyhow::Result<()> {
    #[derive(Deserialize)]
    struct Count {
        rows: u64,
    }
    let expired = match expired_at {
        Some(_) => " AND expires_at <= toDateTime({now:Int64}, 'UTC')",
        None => "",
    };
    let condition =
        format!("team_id = {{team:Int64}} AND session_id IN {{sessions:Array(String)}}{expired}");
    for ids in sessions.chunks(IDS_PER_QUERY) {
        let statement = |sql: String| {
            let statement = context.clickhouse.statement(sql);
            let statement = statement
                .param("team", team)
                .param_array("sessions", ids)
                .setting("output_format_json_quote_64bit_integers", 0);
            match expired_at {
                Some(now) => statement.param("now", now),
                None => statement,
            }
        };
        // Without a lock first, as there is mostly nothing to do. A delete rewrites
        // parts also then.
        let mut tables = vec![];
        for table in ["replay_console_logs", "replay_blocks"] {
            let count = format!("SELECT count() AS rows FROM {table} WHERE {condition}");
            let count: Vec<Count> = statement(count).rows().await?;
            if count.iter().any(|count| count.rows > 0) {
                tables.push(table);
            }
        }
        if tables.is_empty() {
            continue;
        }
        let alone = lock_removal(context).await?;
        if tables.contains(&"replay_blocks") {
            // Also files with a copy that another one replaced: it is not read any
            // more, but the data is still there.
            let locations = format!("(SELECT location FROM replay_blocks WHERE {condition})");
            let left = rows_in_files(&format!("location, NOT ({condition}) AS stays"), &locations);
            let files = statement(format!(
                "SELECT location, toInt64(sum(stays)) AS rows_left FROM ({left} UNION ALL \
                 SELECT location, 0 AS stays FROM replay_blocks WHERE {condition}) GROUP BY location"
            ));
            let files = files.timeout(Duration::from_secs(600)).rows().await?;
            note(context, files).await?;
        }
        steps::reached("after the note").await;
        for table in tables {
            let delete = statement(format!("DELETE FROM {table} WHERE {condition}"));
            let delete = delete.setting("lightweight_deletes_sync", 1);
            delete.timeout(Duration::from_secs(600)).execute().await?;
        }
        alone.commit().await?;
    }
    Ok(())
}
