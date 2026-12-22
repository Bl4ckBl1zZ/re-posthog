//! Writing recordings that were made elsewhere, for the migration.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use app_core::context::Context;
use app_core::ids::TeamId;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::value::RawValue;
use tokio::task::spawn_blocking;
use uuid::Uuid;

pub use crate::rrweb::{ConsoleLog, Figures};
use crate::store::{self, Block, Compressor, Sessions, Write};

/// A part of an old recording: some events of one window.
#[derive(Debug, Clone)]
pub struct OldBlock {
    pub team_id: TeamId,
    pub session_id: String,
    /// The same on every run, such as a uuid made from the block's old address and
    /// its window.
    pub block_id: Uuid,
    pub window_id: String,
    pub distinct_id: String,
    pub first_timestamp: DateTime<Utc>,
    pub last_timestamp: DateTime<Utc>,
    /// Added up over the blocks of a recording. If the old system only has figures for
    /// the whole recording, give them to one block and leave the others at 0.
    pub figures: Figures,
    pub first_url: String,
    /// `web` or `mobile`.
    pub snapshot_source: String,
    /// Later runs of the expiry job delete it after this time, unless it is in a
    /// playlist. Copy playlists first.
    pub expires_at: DateTime<Utc>,
    /// `["<window>",<event>]` and a line feed for each event, as in PostHog's v2 blocks
    /// after decompression. Stored unchanged. See [`split_windows`].
    pub lines: Bytes,
    pub console_logs: Vec<ConsoleLog>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub written: usize,
    /// Stored by an earlier run, or live.
    pub existing: usize,
    /// Of recordings that were deleted here.
    pub deleted: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    /// Nothing of this call was written. Trying again does not help.
    #[error("block {block_id}: {reason}")]
    Invalid {
        block_id: Uuid,
        reason: &'static str,
    },
    /// Part of it may be written. Call again with the same blocks.
    #[error(transparent)]
    Failed(#[from] anyhow::Error),
}

/// Writes the blocks into one file. Can be repeated, also while uploads arrive, and
/// from another process than the server. Blocks that exist are left out, and a live
/// block with the same id wins. Give 10 to 50 MB of lines in one call: less makes many
/// small files, and all of it is in memory.
pub async fn import(context: &Context, blocks: Vec<OldBlock>) -> Result<ImportReport, ImportError> {
    let mut sessions = Sessions::new();
    for block in &blocks {
        let ids = sessions.entry(block.team_id).or_default();
        ids.insert(block.session_id.clone());
    }
    let deleted = store::deleted(context, &sessions).await;
    let deleted = deleted.map_err(anyhow::Error::from)?;
    let mut existing = existing(context, &blocks).await?;
    let mut report = ImportReport::default();
    let mut wanted = blocks;
    wanted.retain(|block| {
        let ids = deleted.get(&block.team_id);
        if ids.is_some_and(|ids| ids.contains(&block.session_id)) {
            report.deleted += 1;
            return false;
        }
        let id = (block.team_id, block.session_id.clone(), block.block_id);
        let is_new = existing.insert(id);
        report.existing += usize::from(!is_new);
        is_new
    });
    report.written = wanted.len();
    let blocks = spawn_blocking(|| compress(wanted)).await;
    let blocks = blocks.map_err(anyhow::Error::from)??;
    Write::new(blocks, None).run(context).await?;
    store::remove_deleted(context, &sessions).await?;
    Ok(report)
}

type Id = (TeamId, String, Uuid);

async fn existing(context: &Context, blocks: &[OldBlock]) -> anyhow::Result<HashSet<Id>> {
    #[derive(Deserialize)]
    struct Row {
        session_id: String,
        block_id: Uuid,
    }
    let mut teams: BTreeMap<TeamId, Vec<&OldBlock>> = BTreeMap::new();
    for block in blocks {
        teams.entry(block.team_id).or_default().push(block);
    }
    let mut found = HashSet::new();
    for (team, blocks) in teams {
        // Two lists have to fit in one request.
        for blocks in blocks.chunks(store::IDS_PER_QUERY / 2) {
            let sessions: BTreeSet<_> = blocks.iter().map(|block| &block.session_id).collect();
            let ids = blocks.iter().map(|block| block.block_id.to_string());
            let rows = context.clickhouse.statement(
                "SELECT DISTINCT session_id, block_id FROM replay_blocks \
                 WHERE team_id = {team:Int64} AND session_id IN {sessions:Array(String)} \
                 AND block_id IN {ids:Array(UUID)}",
            );
            let rows = rows.param("team", team).param_array("sessions", sessions);
            let rows: Vec<Row> = rows.param_array("ids", ids).rows().await?;
            found.extend(
                rows.into_iter()
                    .map(|row| (team, row.session_id, row.block_id)),
            );
        }
    }
    Ok(found)
}

fn compress(blocks: Vec<OldBlock>) -> Result<Vec<Block>, ImportError> {
    let mut compressor = Compressor::new().map_err(anyhow::Error::from)?;
    let compress = |old: OldBlock| {
        check(&old)?;
        let data = compressor.compress(&old.lines);
        Ok(Block {
            team_id: old.team_id,
            session_id: old.session_id,
            block_id: old.block_id,
            window_id: old.window_id,
            distinct_id: old.distinct_id,
            first_timestamp: old.first_timestamp.timestamp_millis(),
            last_timestamp: old.last_timestamp.timestamp_millis(),
            figures: old.figures,
            first_url: old.first_url,
            snapshot_source: old.snapshot_source,
            expires_at: store::limit_expiry(old.expires_at.timestamp()),
            // Lower than any live block.
            version: 0,
            data: data.map_err(anyhow::Error::from)?,
            console_logs: old.console_logs,
        })
    };
    blocks.into_iter().map(compress).collect()
}

fn check(block: &OldBlock) -> Result<(), ImportError> {
    let invalid = |reason| {
        let block_id = block.block_id;
        Err(ImportError::Invalid { block_id, reason })
    };
    if block.lines.is_empty() {
        return invalid("it has no events");
    }
    if !block.lines.ends_with(b"\n") {
        return invalid("the last line is not complete");
    }
    if block.first_timestamp > block.last_timestamp {
        return invalid("it ends before it starts");
    }
    for line in lines(&block.lines) {
        match window(line) {
            Some(window) if window == block.window_id => {}
            Some(_) => return invalid("it has events of another window"),
            None => return invalid("a line is not a window and an event"),
        }
    }
    Ok(())
}

/// Splits at line feeds only. Events hold other characters that some call line ends.
fn lines(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split_inclusive(|byte| *byte == b'\n')
}

fn window(line: &[u8]) -> Option<String> {
    let (window, event): (String, &RawValue) = serde_json::from_slice(line).ok()?;
    event.get().starts_with('{').then_some(window)
}

/// Sorts the lines of a block into its windows, in the order in which they appear.
/// Empty lines are left out. `None` if a line is not a window and an event.
pub fn split_windows(text: &[u8]) -> Option<Vec<(String, Bytes)>> {
    let mut windows: Vec<(String, Vec<u8>)> = vec![];
    for line in lines(text) {
        if line.trim_ascii().is_empty() {
            continue;
        }
        let name = window(line)?;
        let index = windows.iter().position(|(known, _)| *known == name);
        let index = index.unwrap_or_else(|| {
            windows.push((name, vec![]));
            windows.len() - 1
        });
        windows[index]
            .1
            .extend(line.strip_suffix(b"\n").unwrap_or(line));
        windows[index].1.push(b'\n');
    }
    let windows = windows.into_iter();
    Some(windows.map(|(name, lines)| (name, lines.into())).collect())
}
