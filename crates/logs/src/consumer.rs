//! Moves uploads from the disk log into ClickHouse. See `app_core::log` for why a batch
//! that a crash interrupted is stored exactly once.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use app_core::clickhouse::ClickHouse;
use app_core::context::Context;
use app_core::log::{Batch, Consumer, Entry, Offset, Record, Start, Stream};
use app_core::patterns::MAX_PROJECT;
use bytes::Bytes;
use serde::Deserialize;
use tokio::task::spawn_blocking;
use tokio::time::sleep;
use uuid::Uuid;

use crate::record::{Head, Signal};
use crate::repeats::{self, Reader};
use crate::rows::{Rows, Target};
use crate::sampling::{self, Buckets, Loaded};
use crate::settings;

pub const STREAM: Stream = Stream::Logs;
pub const CONSUMER: Consumer = Consumer::Ingest;

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// Records are read in parts of this size. They are compressed.
    pub read_bytes: usize,
    /// Rows in one insert, about. A single upload can have more.
    pub batch_bytes: usize,
    /// How long uploads wait for others, to share an insert. They are safe in the log.
    pub wait: Duration,
    /// Longest pause between attempts.
    pub max_pause: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            read_bytes: 8 * 1024 * 1024,
            batch_bytes: 32 * 1024 * 1024,
            wait: Duration::from_secs(1),
            max_pause: Duration::from_secs(30),
        }
    }
}

/// Never ends. Can be dropped at any point, like a crash.
pub async fn run(context: &Context, settings: Settings) {
    let first = Duration::from_millis(250).min(settings.max_pause);
    let mut pause = first;
    let mut hurry = false;
    let mut registered = false;
    let mut buckets = Buckets::default();
    loop {
        let step = async {
            if !registered {
                context
                    .log
                    .register(STREAM, CONSUMER, Start::Oldest)
                    .await?;
                registered = true;
            }
            next_batch(context, settings, hurry, &mut buckets).await
        };
        match step.await {
            Ok(more) => {
                hurry = more;
                pause = first;
            }
            Err(error) => {
                // Texts of ClickHouse can hold values, and are not in it.
                tracing::error!(%error, "storing logs failed, trying again");
                sleep(pause).await;
                pause = (pause * 2).min(settings.max_pause);
            }
        }
    }
}

/// Returns if records were left that did not fit.
async fn next_batch(
    context: &Context,
    settings: Settings,
    hurry: bool,
    buckets: &mut Buckets,
) -> anyhow::Result<bool> {
    let log = &context.log;
    let position = log.position(STREAM, CONSUMER).await?;
    let start = position.committed;
    if position.prepared.is_none() {
        log.wait_for(STREAM, start).await?;
        if !hurry {
            sleep(settings.wait).await;
        }
    }
    let batch = log
        .read(STREAM, start, position.prepared, settings.read_bytes)
        .await?;
    let end = position
        .prepared
        .unwrap_or_else(|| fitting(&batch, start, settings.batch_bytes));
    if end == start {
        return Ok(false);
    }
    // Also for a batch that a crash interrupted.
    let token = log.prepare(STREAM, CONSUMER, end).await?;
    let is_again = position.prepared.is_some();
    process(context, settings, batch, end, (&token, is_again), buckets).await?;
    log.commit(STREAM, CONSUMER, end).await?;
    Ok(position.prepared.is_none() && log.bounds(STREAM).await?.end > end)
}

/// The end of a batch whose rows have about this size.
fn fitting(batch: &Batch, start: Offset, bytes: usize) -> Offset {
    let mut sum = 0;
    for entry in &batch.entries {
        let Entry::Record(record) = entry else {
            continue;
        };
        let size = Head::decode(&record.payload).map_or(0, |(head, _)| head.row_bytes);
        sum += size;
        if sum > bytes && record.offset > start {
            return record.offset;
        }
    }
    batch.next
}

/// With the token of the batch, and whether it was tried before.
pub async fn process(
    context: &Context,
    settings: Settings,
    mut batch: Batch,
    end: Offset,
    (token, is_again): (&str, bool),
    buckets: &mut Buckets,
) -> anyhow::Result<()> {
    let mut targets = HashMap::new();
    let mut rows = Rows::new(buckets.clone());
    loop {
        let heads = heads(&batch, end);
        let uploads: Vec<_> = heads.iter().map(|(offset, head)| (*offset, head)).collect();
        // Before anything is stored, and the same again after a crash.
        let repeats = repeats::find(&context.postgres, Reader::Store, &uploads).await?;
        if !repeats.is_empty() {
            tracing::info!(
                count = repeats.len(),
                "left out uploads of logs that were sent again"
            );
        }
        for entry in batch.entries {
            match entry {
                Entry::Record(record) if repeats.contains(&record.offset) => {}
                Entry::Record(record) if record.offset < end => {
                    rows = add(context, &mut targets, rows, record).await?;
                }
                Entry::Record(_) => {}
                Entry::Lost { offsets, reason } => {
                    tracing::error!(?offsets, reason, "the log lost logs or traces");
                }
            }
        }
        if batch.next >= end {
            break;
        }
        let from = batch.next;
        batch = context
            .log
            .read(STREAM, from, Some(end), settings.read_bytes)
            .await?;
        anyhow::ensure!(batch.next > from, "the log ends before the batch");
    }
    let mut left = std::mem::take(&mut rows.buckets);
    let suggestions = rows.suggestions();
    if is_again {
        wait_for_insert(&context.clickhouse, token).await?;
    }
    for (table, rows) in [("logs", rows.logs), ("trace_spans", rows.spans)] {
        let (rows, known) = match is_again {
            true => {
                let missing = missing(&context.clickhouse, table, rows).await?;
                (missing, Known::ByRows)
            }
            false => (rows, Known::ByToken),
        };
        insert(&context.clickhouse, table, rows, token, known).await?;
    }
    // Only for suggestions: after a crash of ClickHouse a number can be wrong, or a name missing
    // until it comes again.
    let known = Known::ByToken;
    insert(
        &context.clickhouse,
        "log_attributes",
        suggestions,
        token,
        known,
    )
    .await?;
    // Not before, since a batch that fails comes again.
    let dropped = left.take_dropped();
    *buckets = left;
    // Only numbers to look at: a batch does not come again for them.
    if let Err(error) = sampling::count_dropped(&context.postgres, dropped).await {
        tracing::warn!(%error, "cannot count what the rules for logs left out");
    }
    Ok(())
}

/// ClickHouse goes on with an insert whose client is gone. What it has stored is only known at
/// its end.
pub async fn wait_for_insert(clickhouse: &ClickHouse, token: &str) -> anyhow::Result<()> {
    const SECONDS: u32 = 60;
    #[derive(Deserialize)]
    struct Running {
        count: u64,
    }
    let sql = "SELECT count() AS count FROM system.processes WHERE query_kind = 'Insert' \
               AND startsWith(Settings['insert_deduplication_token'], {token:String})";
    for _ in 0..SECONDS {
        let running = clickhouse.statement(sql).param("token", token);
        let running: Vec<Running> = running.rows().await?;
        if running.iter().all(|running| running.count == 0) {
            return Ok(());
        }
        sleep(Duration::from_secs(1)).await;
    }
    anyhow::bail!("an insert of an earlier try is still running")
}

/// What a try before has not stored.
///
/// The tokens that ClickHouse remembers do not tell. It does not fsync them as it does the rows,
/// so after a power cut the rows can be there and the token forgotten. And it writes a token
/// before the rows are in their place, so after a kill the token can be there and the rows gone.
async fn missing(clickhouse: &ClickHouse, table: &str, rows: Vec<u8>) -> anyhow::Result<Vec<u8>> {
    #[derive(Deserialize)]
    struct Row {
        team_id: i64,
        uuid: Uuid,
        timestamp: String,
        observed_timestamp: String,
    }
    #[derive(Deserialize)]
    struct Found {
        uuid: Uuid,
    }
    let lines = || rows.split_inclusive(|byte| *byte == b'\n');
    let mut teams = BTreeSet::new();
    let (mut times, mut arrived) = (Span::default(), Span::default());
    for line in lines() {
        let row: Row = serde_json::from_slice(line)?;
        teams.insert(row.team_id);
        times.add(row.timestamp);
        arrived.add(row.observed_timestamp);
    }
    let (Some(times), Some(arrived)) = (times.0, arrived.0) else {
        return Ok(rows);
    };
    let teams: Vec<_> = teams.iter().map(i64::to_string).collect();
    // Rows of the same seconds, so about those of the batch.
    let sql = format!(
        "SELECT uuid FROM {table} WHERE team_id IN {{teams:Array(Int64)}} \
         AND timestamp BETWEEN {{from:DateTime64(6, 'UTC')}} AND {{to:DateTime64(6, 'UTC')}} \
         AND observed_timestamp BETWEEN {{first:DateTime64(6, 'UTC')}} \
         AND {{last:DateTime64(6, 'UTC')}}"
    );
    let found = clickhouse
        .statement(sql)
        .param("teams", format!("[{}]", teams.join(",")))
        .param("from", times.0)
        .param("to", times.1)
        .param("first", arrived.0)
        .param("last", arrived.1)
        .timeout(Duration::from_secs(120));
    let found: Vec<Found> = found.rows().await?;
    let found: HashSet<Uuid> = found.into_iter().map(|row| row.uuid).collect();
    let (mut left, mut count) = (vec![], 0);
    for line in lines() {
        let row: Row = serde_json::from_slice(line)?;
        if found.contains(&row.uuid) {
            count += 1;
        } else {
            left.extend_from_slice(line);
        }
    }
    if count > 0 {
        tracing::info!(
            table,
            count,
            "rows of an interrupted batch were stored already"
        );
    }
    Ok(left)
}

/// The first and the last of some times, as text that sorts like them.
#[derive(Default)]
struct Span(Option<(String, String)>);

impl Span {
    fn add(&mut self, time: String) {
        match &mut self.0 {
            None => self.0 = Some((time.clone(), time)),
            Some((first, _)) if time < *first => *first = time,
            Some((_, last)) if time > *last => *last = time,
            Some(_) => {}
        }
    }
}

/// Of the uploads before `end`. What cannot be read is dealt with later.
fn heads(batch: &Batch, end: Offset) -> Vec<(Offset, Head)> {
    let records = batch.entries.iter().filter_map(|entry| match entry {
        Entry::Record(record) if record.offset < end => Some(record),
        _ => None,
    });
    let heads = records.map(|record| (record.offset, Head::decode(&record.payload)));
    heads
        .filter_map(|(offset, head)| Some((offset, head.ok()?.0)))
        .collect()
}

/// Where rows of a token go, with its rules.
type Place = (Target, Arc<Loaded>);

async fn add(
    context: &Context,
    targets: &mut HashMap<String, Option<Place>>,
    mut rows: Rows,
    record: Record,
) -> anyhow::Result<Rows> {
    let (head, body) = match Head::decode(&record.payload) {
        Ok(decoded) => decoded,
        Err(error) => {
            keep_unreadable(context, record, &error).await?;
            return Ok(rows);
        }
    };
    if !targets.contains_key(&head.token) {
        // Rules of many projects do not fit into memory together. Those that are needed again
        // are loaded again.
        let used = targets.values().flatten().map(|(_, rules)| rules.bytes());
        if used.sum::<usize>() > MAX_PROJECT {
            targets.clear();
        }
        let target = target(context, &head.token).await?;
        if target.is_none() {
            tracing::warn!("dropped logs or traces for a token that no project has");
        }
        targets.insert(head.token.clone(), target);
    }
    let Some((target, rules)) = targets[&head.token].clone() else {
        return Ok(rows);
    };
    let sizes = (rows.logs.len(), rows.spans.len());
    let (mut rows, added) = spawn_blocking(move || {
        let rules = match head.signal {
            Signal::Logs => &rules.logs,
            Signal::Traces => &rules.spans,
        };
        let added = head
            .body(&body)
            .and_then(|body| rows.add(&head, &body, &target, rules));
        (rows, added)
    })
    .await?;
    if let Err(error) = added {
        rows.logs.truncate(sizes.0);
        rows.spans.truncate(sizes.1);
        keep_unreadable(context, record, &error).await?;
    }
    Ok(rows)
}

async fn target(context: &Context, token: &str) -> anyhow::Result<Option<Place>> {
    let Some(team) = context.teams.by_token_to_store(token).await? else {
        return Ok(None);
    };
    let settings = settings::read(context, &team).await?;
    let rules = sampling::load(&context.postgres, team.id).await?;
    let target = Target {
        team: team.id,
        logs_days: settings.retention_days,
        traces_days: settings.traces_retention_days,
    };
    Ok(Some((target, Arc::new(rules))))
}

/// Only a mistake in the program makes such records. They are not thrown away.
async fn keep_unreadable(
    context: &Context,
    record: Record,
    error: &anyhow::Error,
) -> anyhow::Result<()> {
    let offset = record.offset;
    tracing::error!(offset, %error, "unreadable logs or traces");
    let mut id = context.log.log_id().to_owned();
    id.retain(|character| character.is_ascii_alphanumeric());
    let key = format!("logs/unreadable/{id}-{offset}");
    context.blobs.put(&key, record.payload).await?;
    Ok(())
}

/// How it is known that rows are not there yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    /// ClickHouse drops them if it remembers the token.
    ByToken,
    /// They were looked for. The token only names the insert for [`wait_for_insert`].
    ByRows,
}

pub async fn insert(
    clickhouse: &ClickHouse,
    table: &str,
    rows: Vec<u8>,
    token: &str,
    known: Known,
) -> anyhow::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let sql = format!("INSERT INTO {table} FORMAT JSONEachRow");
    let mut insert = clickhouse
        .statement(sql)
        // The same blocks of rows each time, or the token would not recognise them.
        .setting("input_format_parallel_parsing", 0)
        .setting("max_insert_threads", 1)
        // Old timestamps can be allowed, and give many days.
        .setting("max_partitions_per_insert_block", 0)
        .timeout(Duration::from_secs(120));
    if known == Known::ByRows {
        insert = insert.setting("deduplicate_insert", "disable");
    }
    insert.insert(Bytes::from(rows), Some(token)).await?;
    Ok(())
}
