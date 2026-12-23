//! Moves uploads from the disk log into ClickHouse. See `app_core::log` for why a batch
//! that a crash interrupted is stored exactly once.

use std::collections::HashMap;
use std::time::Duration;

use app_core::context::Context;
use app_core::log::{Batch, Consumer, Entry, Offset, Record, Start, Stream};
use bytes::Bytes;
use tokio::task::spawn_blocking;
use tokio::time::sleep;

use crate::record::Head;
use crate::rows::{Rows, Target};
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
    loop {
        let step = async {
            if !registered {
                context
                    .log
                    .register(STREAM, CONSUMER, Start::Oldest)
                    .await?;
                registered = true;
            }
            next_batch(context, settings, hurry).await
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
async fn next_batch(context: &Context, settings: Settings, hurry: bool) -> anyhow::Result<bool> {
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
    process(context, settings, batch, end, &token).await?;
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

async fn process(
    context: &Context,
    settings: Settings,
    mut batch: Batch,
    end: Offset,
    token: &str,
) -> anyhow::Result<()> {
    let mut targets = HashMap::new();
    let mut rows = Rows::default();
    loop {
        for entry in batch.entries {
            match entry {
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
    let suggestions = rows.suggestions();
    for (table, rows) in [
        ("logs", rows.logs),
        ("trace_spans", rows.spans),
        ("log_attributes", suggestions),
    ] {
        insert(context, table, rows, token).await?;
    }
    Ok(())
}

async fn add(
    context: &Context,
    targets: &mut HashMap<String, Option<Target>>,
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
        let target = target(context, &head.token).await?;
        if target.is_none() {
            tracing::warn!("dropped logs or traces for a token that no project has");
        }
        targets.insert(head.token.clone(), target);
    }
    let Some(target) = targets[&head.token] else {
        return Ok(rows);
    };
    let sizes = (rows.logs.len(), rows.spans.len());
    let (mut rows, added) = spawn_blocking(move || {
        let added = head
            .body(&body)
            .and_then(|body| rows.add(&head, &body, &target));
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

async fn target(context: &Context, token: &str) -> anyhow::Result<Option<Target>> {
    let Some(team) = context.teams.by_token_to_store(token).await? else {
        return Ok(None);
    };
    let settings = settings::read(context, &team).await?;
    Ok(Some(Target {
        team: team.id,
        logs_days: settings.retention_days,
        traces_days: settings.traces_retention_days,
    }))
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

async fn insert(context: &Context, table: &str, rows: Vec<u8>, token: &str) -> anyhow::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let sql = format!("INSERT INTO {table} FORMAT JSONEachRow");
    let insert = context
        .clickhouse
        .statement(sql)
        // The same blocks of rows each time, or the token would not recognise them.
        .setting("input_format_parallel_parsing", 0)
        .setting("max_insert_threads", 1)
        // Old timestamps can be allowed, and give many days.
        .setting("max_partitions_per_insert_block", 0)
        .timeout(Duration::from_secs(120));
    insert.insert(Bytes::from(rows), Some(token)).await?;
    Ok(())
}
