//! Moves uploads from the log into storage.
//!
//! One batch of the log becomes one file, with one block for each upload. See
//! [`store`](crate::store) for what a crash can leave.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use app_core::context::Context;
use app_core::event::{CapturedReplay, LogRecord, RecordError};
use app_core::ids::TeamId;
use app_core::log::{Batch, Consumer, Entry, Offset, Record, Start, Stream};
use app_core::teams::Team;
use tokio::task::spawn_blocking;
use tokio::time::sleep;

use crate::files::UNREADABLE_PREFIX;
use crate::metrics::{COUNTERS, add};
use crate::rrweb::{self, Activity, Unusable};
use crate::steps;
use crate::store::{self, Block, BlockId, Compressor, Part, Sessions, Write};

const STREAM: Stream = Stream::Replay;
const CONSUMER: Consumer = Consumer::Ingest;
const DAY_MS: i64 = 24 * 3600 * 1000;

/// Uploads with times further away than this from their arrival are not stored.
const MAX_DISTANCE_MS: i64 = 7 * DAY_MS;

/// PostHog's limit, in bytes. The window is stored with every event.
const MAX_WINDOW_ID: usize = 1024;

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// Size of a batch, as records in the log. Limits memory too, except that one
    /// record can be larger.
    pub batch_bytes: usize,
    /// How long uploads wait for others, to share a file. They are safe in the log.
    pub wait: Duration,
    /// Longest pause between attempts.
    pub max_pause: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            batch_bytes: 16 * 1024 * 1024,
            wait: Duration::from_secs(30),
            max_pause: Duration::from_secs(60),
        }
    }
}

/// Never ends. Can be dropped at any point, like a crash.
pub async fn run(context: &Context, settings: Settings) {
    let mut pauses = Pauses::new(settings.max_pause);
    while let Err(error) = context.log.register(STREAM, CONSUMER, Start::Oldest).await {
        pauses.after(&error.into()).await;
    }
    let mut hurry = false;
    loop {
        match next_batch(context, settings, hurry).await {
            Ok(full) => {
                hurry = full;
                pauses = Pauses::new(settings.max_pause);
            }
            Err(error) => pauses.after(&error).await,
        }
    }
}

struct Pauses {
    next: Duration,
    max: Duration,
}

impl Pauses {
    fn new(max: Duration) -> Self {
        let next = Duration::from_millis(250).min(max);
        Self { next, max }
    }

    async fn after(&mut self, error: &anyhow::Error) {
        add(&COUNTERS.errors, 1);
        tracing::error!(%error, "storing recordings failed, trying again");
        sleep(self.next).await;
        self.next = (self.next * 2).min(self.max);
    }
}

/// Returns if records were left that did not fit.
async fn next_batch(context: &Context, settings: Settings, hurry: bool) -> anyhow::Result<bool> {
    let log = &context.log;
    let position = log.position(STREAM, CONSUMER).await?;
    let start = position.committed;
    steps::reached("before reading").await;
    if position.prepared.is_none() {
        log.wait_for(STREAM, start).await?;
        if !hurry {
            sleep(settings.wait).await;
        }
    }
    // Those that arrive during the work wait again. Otherwise steady traffic would give
    // a file for every few of them.
    let known_end = log.bounds(STREAM).await?.end;
    let max_bytes = settings.batch_bytes;
    let batch = log
        .read(STREAM, start, position.prepared, max_bytes)
        .await?;
    let end = position.prepared.unwrap_or(batch.next);
    if end == start {
        return Ok(false);
    }
    // Also for a batch that a crash interrupted.
    let token = log.prepare(STREAM, CONSUMER, end).await?;
    steps::reached("after prepare").await;
    let is_repeat = position.prepared.is_some();
    process(context, settings, start..end, (token, is_repeat), batch).await?;
    Ok(position.prepared.is_none() && end < known_end)
}

async fn process(
    context: &Context,
    settings: Settings,
    range: Range<Offset>,
    (token, is_repeat): (String, bool),
    mut batch: Batch,
) -> anyhow::Result<()> {
    let log = &context.log;
    let mut pending = Pending::default();
    loop {
        pending.add(context, batch.entries).await?;
        if batch.next >= range.end {
            break;
        }
        let from = batch.next;
        batch = log
            .read(STREAM, from, Some(range.end), settings.batch_bytes)
            .await?;
        anyhow::ensure!(batch.next > from, "the log ends before the batch");
    }
    let sessions = std::mem::take(&mut pending.sessions);
    store::note(context, std::mem::take(&mut pending.replaced)).await?;
    // ClickHouse would take the rows of a repaired batch for those that it has.
    let token = pending.repaired_files.iter().fold(token, |token, file| {
        uuid::Uuid::new_v5(
            &uuid::Uuid::NAMESPACE_OID,
            format!("{token} {file}").as_bytes(),
        )
        .to_string()
    });
    let blocks = pending.finish();
    let count = blocks.len();
    let mut write = Write::new(blocks, Some(token), is_repeat);
    let mut pauses = Pauses::new(settings.max_pause);
    // Here and not in `run`, or an outage would leave a file for each attempt.
    while let Err(error) = write.run(context).await {
        pauses.after(&error).await;
    }
    // Also for those that were skipped: an earlier attempt may have stored them.
    store::remove_deleted(context, &sessions).await?;
    steps::reached("before commit").await;
    log.commit(STREAM, CONSUMER, range.end).await?;
    steps::reached("after commit").await;
    add(&COUNTERS.blocks, count);
    COUNTERS.oldest.store(0, Relaxed);
    Ok(())
}

/// The part of a batch that has been read.
#[derive(Default)]
struct Pending {
    blocks: Vec<Block>,
    known: HashSet<BlockId>,
    /// Imported blocks that this batch replaces.
    replaced: Vec<Part>,
    /// Files that are gone, although rows point to them. Their blocks are written again.
    repaired_files: BTreeSet<String>,
    /// By recording, with the index of the block.
    activity: HashMap<(TeamId, String), Vec<(Activity, usize)>>,
    sessions: Sessions,
}

type Decoded = (Vec<CapturedReplay>, Vec<Record>);

fn decode(entries: Vec<Entry>) -> Decoded {
    let (mut uploads, mut unreadable) = (vec![], vec![]);
    for entry in entries {
        match entry {
            Entry::Record(record) => match CapturedReplay::decode(&record.payload) {
                Ok(upload) => uploads.push(upload),
                Err(error) => {
                    // The text of the error can hold data of customers.
                    let reason = match error {
                        RecordError::Empty => "empty",
                        RecordError::UnknownVersion(_) => "unknown version",
                        RecordError::Json(_) => "wrong content",
                    };
                    tracing::error!(offset = record.offset, reason, "unreadable recording");
                    unreadable.push(record);
                }
            },
            Entry::Lost { offsets, reason } => {
                tracing::error!(?offsets, reason, "the log lost recordings");
                let count = offsets.end.saturating_sub(offsets.start);
                COUNTERS.lost_records.fetch_add(count, Relaxed);
            }
        }
    }
    (uploads, unreadable)
}

impl Pending {
    async fn add(&mut self, context: &Context, entries: Vec<Entry>) -> anyhow::Result<()> {
        let (uploads, unreadable) = spawn_blocking(|| decode(entries)).await?;
        if let Some(first) = uploads.first().filter(|_| self.blocks.is_empty()) {
            let received = first.received_at.timestamp_millis();
            COUNTERS.oldest.store(received, Relaxed);
        }
        for record in unreadable {
            keep_unreadable(context, record).await?;
        }
        let mut teams: HashMap<String, Option<Arc<Team>>> = HashMap::new();
        for upload in &uploads {
            // Postgres fails on NUL, and then nothing would go on.
            if !teams.contains_key(&upload.token) && !upload.token.contains('\0') {
                let team = context.teams.by_token_to_store(&upload.token).await?;
                teams.insert(upload.token.clone(), team);
            }
        }
        let mut sessions = Sessions::new();
        let mut wanted = vec![];
        for upload in uploads {
            let Some(team) = teams.get(&upload.token).cloned().flatten() else {
                add(&COUNTERS.dropped_unknown_token, 1);
                continue;
            };
            let is_window = upload.window_id.len() <= MAX_WINDOW_ID;
            if !is_window || !store::is_session_id(&upload.session_id) {
                add(&COUNTERS.dropped_wrong_id, 1);
                continue;
            }
            let session = upload.session_id.clone();
            sessions.entry(team.id).or_default().insert(session);
            if team.replay_enabled {
                wanted.push((team, upload));
            } else {
                add(&COUNTERS.dropped_disabled, 1);
            }
        }
        let deleted = store::deleted(context, &sessions).await?;
        for (team, ids) in sessions {
            self.sessions.entry(team).or_default().extend(ids);
        }
        wanted.retain(|(team, upload)| {
            let ids = deleted.get(&team.id);
            let is_deleted = ids.is_some_and(|ids| ids.contains(&upload.session_id));
            let is_new = !is_deleted && self.known.insert(block_id(team, upload));
            add(&COUNTERS.dropped_deleted, usize::from(is_deleted));
            add(
                &COUNTERS.dropped_repeated,
                usize::from(!is_deleted && !is_new),
            );
            is_new
        });
        self.leave_out_stored(context, &mut wanted).await?;
        for (block, activity) in spawn_blocking(|| build_blocks(wanted)).await?? {
            let id = (block.team_id, block.session_id.clone());
            let index = self.blocks.len();
            let activity = activity.into_iter().map(|activity| (activity, index));
            self.activity.entry(id).or_default().extend(activity);
            self.blocks.push(block);
        }
        Ok(())
    }

    /// Leaves out what an earlier batch stored, or this one before a crash. A copy would
    /// replace the old block, and leave its data behind in the old file.
    async fn leave_out_stored(
        &mut self,
        context: &Context,
        wanted: &mut Vec<(Arc<Team>, CapturedReplay)>,
    ) -> anyhow::Result<()> {
        let ids = wanted.iter().map(|(team, upload)| block_id(team, upload));
        let stored = store::stored_blocks(context, ids).await?;
        if !stored.missing_files.is_empty() {
            let files = stored.missing_files.len();
            tracing::warn!(files, "files of recordings are missing, writing them again");
        }
        self.repaired_files.extend(stored.missing_files);
        wanted.retain(|(team, upload)| {
            let copies = stored.blocks.get(&block_id(team, upload));
            let is_live = copies.is_some_and(|copies| copies.iter().any(|copy| !copy.is_import));
            add(&COUNTERS.dropped_repeated, usize::from(is_live));
            for copy in copies.into_iter().flatten().filter(|_| !is_live) {
                let part = Part::new(copy.location.clone(), &copy.range);
                self.replaced.push(part);
            }
            !is_live
        });
        Ok(())
    }

    /// Active time is counted over all uploads of a recording in this batch.
    fn finish(mut self) -> Vec<Block> {
        for events in self.activity.values_mut() {
            rrweb::active_time(events, |index, time| {
                self.blocks[index].figures.active_milliseconds += time;
            });
        }
        self.blocks
    }
}

fn block_id(team: &Team, upload: &CapturedReplay) -> BlockId {
    BlockId {
        team_id: team.id,
        session_id: upload.session_id.clone(),
        block_id: upload.uuid,
    }
}

/// Only a mistake in the program makes such records. They are not thrown away.
pub async fn keep_unreadable(context: &Context, record: Record) -> anyhow::Result<()> {
    let mut id = context.log.log_id().to_owned();
    id.retain(|character| character.is_ascii_alphanumeric());
    // Ends with the time, for the job that deletes it.
    let prefix = format!("{UNREADABLE_PREFIX}{id}-{}-", record.offset);
    // A repeated batch leaves the first one alone.
    if context.blobs.list(&prefix, &prefix, 1).await?.is_empty() {
        let key = format!("{prefix}{}", uuid::Uuid::now_v7());
        context.blobs.put(&key, record.payload).await?;
    }
    add(&COUNTERS.unreadable_records, 1);
    Ok(())
}

fn build_blocks(
    uploads: Vec<(Arc<Team>, CapturedReplay)>,
) -> std::io::Result<Vec<(Block, Vec<Activity>)>> {
    let mut compressor = Compressor::new()?;
    let mut blocks = vec![];
    for (team, upload) in uploads {
        blocks.extend(build_block(&team, upload, &mut compressor)?);
    }
    Ok(blocks)
}

fn build_block(
    team: &Team,
    upload: CapturedReplay,
    compressor: &mut Compressor,
) -> std::io::Result<Option<(Block, Vec<Activity>)>> {
    let received = upload.received_at.timestamp_millis();
    let sent = upload.sent_at.map(|sent| sent.timestamp_millis());
    let skew = rrweb::clock_skew(sent, received);
    let with_logs = team.settings["capture_console_log_opt_in"] == true;
    let items = upload.items.get();
    let mut read = match rrweb::read(items, &upload.window_id, skew, with_logs) {
        Ok(read) => read,
        Err(reason) => {
            let counter = match reason {
                Unusable::Empty => &COUNTERS.dropped_empty,
                Unusable::TooLarge => &COUNTERS.dropped_too_large,
            };
            add(counter, 1);
            return Ok(None);
        }
    };
    // Compared with the arrival and not with now, so that waiting loses nothing.
    let distance = |time: i64| time.abs_diff(received) >= MAX_DISTANCE_MS.unsigned_abs();
    if distance(read.first_timestamp) || distance(read.last_timestamp) {
        add(&COUNTERS.dropped_wrong_time, 1);
        return Ok(None);
    }
    add(&COUNTERS.skipped_items, read.skipped);
    add(&COUNTERS.raw_bytes, read.lines.len());
    add(&COUNTERS.skipped_logs, read.limit_logs());
    let retention = i64::from(team.replay_retention_days) * DAY_MS;
    let block = Block {
        team_id: team.id,
        session_id: upload.session_id,
        block_id: upload.uuid,
        window_id: upload.window_id,
        distinct_id: upload.distinct_id,
        first_timestamp: read.first_timestamp,
        last_timestamp: read.last_timestamp,
        figures: read.figures,
        first_url: read.first_url,
        snapshot_source: upload.snapshot_source,
        expires_at: store::limit_expiry((read.first_timestamp + retention) / 1000),
        version: upload.received_at.timestamp_micros().unsigned_abs(),
        data: compressor.compress(&read.lines)?,
        console_logs: read.console_logs,
    };
    Ok(Some((block, read.activity)))
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;
    use std::sync::Mutex;

    use tracing::field::{Field, Visit};
    use tracing::span;

    use super::*;

    /// Collects everything that is logged.
    #[derive(Clone, Default)]
    struct Logged(Arc<Mutex<String>>);

    struct Text<'a>(&'a mut String);

    impl Visit for Text<'_> {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            write!(self.0, "{field}={value:?} ").unwrap();
        }
    }

    impl tracing::Subscriber for Logged {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }
        fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
        fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            event.record(&mut Text(&mut self.0.lock().unwrap()));
        }
        fn enter(&self, _: &span::Id) {}
        fn exit(&self, _: &span::Id) {}
    }

    #[test]
    fn unreadable_records_are_not_logged() {
        let record = Record {
            offset: 7,
            payload: "\u{1}\"secret@example.com\"".into(),
        };
        let logged = Logged::default();
        tracing::subscriber::with_default(logged.clone(), || {
            assert_eq!(decode(vec![Entry::Record(record)]).1.len(), 1);
        });
        let text = logged.0.lock().unwrap().clone();
        assert!(
            text.contains("offset=7") && text.contains("wrong content"),
            "{text}"
        );
        assert!(!text.contains("secret"), "{text}");
    }
}
