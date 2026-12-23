//! Writing recordings that were made elsewhere, for the migration.

use std::collections::{HashMap, HashSet};

use app_core::context::Context;
use app_core::ids::TeamId;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde_json::value::RawValue;
use tokio::task::spawn_blocking;
use uuid::Uuid;

pub use crate::rrweb::{ConsoleLog, Figures};
use crate::steps;
use crate::store::{
    self, Block, BlockId, Compressor, Part, Sessions, Write, current_blocks, is_session_id,
    stored_blocks,
};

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
    import_again(context, blocks, &HashSet::new()).await
}

/// Like [`import`], but writes the blocks in `again` also if they are here: with other events,
/// or in a file that is damaged. The row that is there counts until the new one is written with
/// its file: of two with the same version ClickHouse takes the later one. Live blocks stay.
pub async fn import_again(
    context: &Context,
    blocks: Vec<OldBlock>,
    again: &HashSet<Uuid>,
) -> Result<ImportReport, ImportError> {
    let mut sessions = Sessions::new();
    for block in &blocks {
        if !is_session_id(&block.session_id) {
            let (block_id, reason) = (block.block_id, "its recording has an impossible id");
            return Err(ImportError::Invalid { block_id, reason });
        }
        let ids = sessions.entry(block.team_id).or_default();
        ids.insert(block.session_id.clone());
    }
    let deleted = store::deleted(context, &sessions).await;
    let deleted = deleted.map_err(anyhow::Error::from)?;
    let ids: Vec<BlockId> = blocks.iter().map(OldBlock::id).collect();
    let stored = stored_blocks(context, ids.iter().cloned()).await;
    let stored = stored?.blocks.into_iter();
    let stays = stored.filter(|(id, copies)| {
        !again.contains(&id.block_id) || copies.iter().any(|copy| !copy.is_import)
    });
    let mut existing: HashSet<BlockId> = stays.map(|(id, _)| id).collect();
    let mut report = ImportReport::default();
    let mut wanted = blocks;
    wanted.retain(|block| {
        let ids = deleted.get(&block.team_id);
        if ids.is_some_and(|ids| ids.contains(&block.session_id)) {
            report.deleted += 1;
            return false;
        }
        let is_new = existing.insert(block.id());
        report.existing += usize::from(!is_new);
        is_new
    });
    report.written = wanted.len();
    let blocks = spawn_blocking(|| compress(wanted)).await;
    let blocks = blocks.map_err(anyhow::Error::from)??;
    Write::new(blocks, None, false).run(context).await?;
    steps::reached("after the import").await;
    note_replaced_copies(context, ids).await?;
    store::remove_deleted(context, &sessions).await?;
    Ok(report)
}

/// What is here of an old block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Same,
    /// Its row or its file is gone.
    Missing,
    /// It has other events, or cannot be read.
    Other,
    /// It has all the events, and more.
    More,
}

/// Reads the blocks back and compares them with what they should be.
pub async fn compare(context: &Context, blocks: &[OldBlock]) -> anyhow::Result<Vec<Kept>> {
    let ids = blocks.iter().map(OldBlock::id);
    let stored = current_blocks(context, ids).await?.blocks;
    let mut kept = Vec::with_capacity(blocks.len());
    for block in blocks {
        let copy = stored.get(&block.id()).and_then(|copies| copies.first());
        let Some(copy) = copy else {
            kept.push(Kept::Missing);
            continue;
        };
        let data = context.blobs.get(&copy.location, copy.range.clone()).await;
        kept.push(match data {
            Ok(data) => {
                let wanted = block.lines.clone();
                spawn_blocking(move || match zstd::decode_all(&data[..]) {
                    Ok(there) if there == wanted => Kept::Same,
                    Ok(there) if there.len() > wanted.len() => {
                        let there: HashSet<&[u8]> = lines(&there).collect();
                        let has_all = lines(&wanted).all(|line| there.contains(line));
                        if has_all { Kept::More } else { Kept::Other }
                    }
                    _ => Kept::Other,
                })
                .await?
            }
            // The file is shorter than its index says.
            Err(app_core::blob::BlobError::NotFound) => Kept::Other,
            Err(error) => return Err(error.into()),
        });
    }
    Ok(kept)
}

/// Hashes of events, for [`has_others`].
pub fn event_hashes(text: &[u8]) -> impl Iterator<Item = u64> {
    use std::hash::{BuildHasher as _, BuildHasherDefault, DefaultHasher};
    lines(text).map(|line| BuildHasherDefault::<DefaultHasher>::default().hash_one(line))
}

/// Whether these blocks have an event here that is not among `known`. What cannot be read has
/// none.
pub async fn has_others(
    context: &Context,
    team_id: TeamId,
    session_id: &str,
    blocks: impl IntoIterator<Item = Uuid>,
    known: &HashSet<u64>,
) -> anyhow::Result<bool> {
    let ids = blocks.into_iter().map(|block_id| BlockId {
        team_id,
        session_id: session_id.to_owned(),
        block_id,
    });
    let stored = current_blocks(context, ids).await?.blocks;
    for copy in stored.values().filter_map(|copies| copies.first()) {
        let data = context.blobs.get(&copy.location, copy.range.clone()).await;
        let data = match data {
            Ok(data) => data,
            Err(app_core::blob::BlobError::NotFound) => continue,
            Err(error) => return Err(error.into()),
        };
        let text = spawn_blocking(move || zstd::decode_all(&data[..])).await?;
        let Ok(text) = text else { continue };
        if event_hashes(&text).any(|hash| !known.contains(&hash)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Where another import or an upload added the same block at the same time.
async fn note_replaced_copies(context: &Context, ids: Vec<BlockId>) -> anyhow::Result<()> {
    let stored = stored_blocks(context, ids).await?.blocks.into_values();
    let copies = stored.filter(|copies| copies.len() > 1).flatten();
    // One of them may still be in use. That is looked up later.
    let replaced = copies.filter(|copy| copy.is_import);
    let replaced = replaced.map(|copy| Part::new(copy.location, &copy.range));
    Ok(store::note(context, replaced.collect()).await?)
}

impl OldBlock {
    fn id(&self) -> BlockId {
        BlockId {
            team_id: self.team_id,
            session_id: self.session_id.clone(),
            block_id: self.block_id,
        }
    }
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
    // A search in the list for each line would take hours for a block with many windows.
    let mut places: HashMap<String, usize> = HashMap::new();
    for line in lines(text) {
        if line.trim_ascii().is_empty() {
            continue;
        }
        let name = window(line)?;
        let index = places.get(&name).copied().unwrap_or_else(|| {
            places.insert(name.clone(), windows.len());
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
