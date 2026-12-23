//! Removes data from files when it is no longer needed.
//!
//! - Rows were deleted on purpose: whoever did it noted what they pointed to, in
//!   `recording_files` and `recording_removed_ranges`. A day later, the hourly job
//!   [`Erase`] deletes the file, or writes it again under the same key with zeros in
//!   those places. Zeros at the end are left out. So the data of a deleted or expired
//!   recording is gone within 7 days.
//! - Data has no rows and no note: a crash left it, or the database was lost and the
//!   files are the only copy. [`Clean`] looks for such files, and [`Erase`] finds such
//!   parts. They go 30 days after someone first saw them. The metric
//!   `files_without_rows` tells how many files there are.
//!
//! All times are those of the slow clock, see [`slow_clock`].
//!
//! Neither touches anything if the store belongs to another installation.
//!
//! Backups: files are never changed by anything else, but here one gets new content
//! under its old name. A backup that compares names and sizes can miss that. It has to
//! compare hashes or times of change too, or it keeps the old content until that backup
//! expires. A restored file may hold data that was erased; no row points to it.

use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use app_core::blob::BlobError;
use app_core::context::Context;
use app_core::jobs::{JobError, JobHandler};
use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgConnection;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::jobs::{go_on, retry, slow_clock};
use crate::metrics::{COUNTERS, add};
use crate::store::{self, FILE_PREFIX, FILES_PER_QUERY};

const INSTALLATION_KEY: &str = "replay-installation";

/// Records that the consumer could not read.
pub const UNREADABLE_PREFIX: &str = "replay-unreadable/";

/// Much longer than rows can take to appear after their file.
const MIN_AGE: TimeDelta = TimeDelta::hours(24);
const UNKNOWN_AGE: TimeDelta = TimeDelta::days(30);

/// So long after rows were deleted, others may still follow at once.
const REST: TimeDelta = TimeDelta::hours(1);
/// After this, a file is not left to rest any more.
const URGENT: TimeDelta = TimeDelta::days(6);

/// If deleted rows are still there after this, nobody is deleting them any more.
const DELETE_AGE: TimeDelta = TimeDelta::days(2);

/// The rest is for the next hour. Enough for 48 GB a day.
const BYTES_PER_RUN: usize = 2 << 30;

const FILES_PER_LIST: usize = 10_000;

/// Fails if the store belongs to another installation. An unclaimed one becomes ours.
pub async fn check_installation(context: &Context) -> anyhow::Result<()> {
    let insert = sqlx::query("INSERT INTO recording_storage DEFAULT VALUES ON CONFLICT DO NOTHING");
    insert.execute(&context.postgres).await?;
    let id: Uuid = sqlx::query_scalar("SELECT installation_id FROM recording_storage")
        .fetch_one(&context.postgres)
        .await?;
    let id = id.to_string();
    match context
        .blobs
        .get(INSTALLATION_KEY, 0..id.len() as u64)
        .await
    {
        Ok(found) => anyhow::ensure!(
            found == id.as_bytes(),
            "the files belong to another installation, or Postgres was lost. Nothing is \
             deleted. If they belong to this one, delete the file `{INSTALLATION_KEY}`"
        ),
        Err(BlobError::NotFound) => context.blobs.put(INSTALLATION_KEY, id.into()).await?,
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// When a file was written, by the end of its name. `None`: not one of ours, so it
/// stays.
fn written_at(key: &str) -> Option<DateTime<Utc>> {
    let id = key.get(key.len().checked_sub(36)?..)?;
    let (seconds, nanoseconds) = Uuid::parse_str(id).ok()?.get_timestamp()?.to_unix();
    DateTime::from_timestamp(i64::try_from(seconds).ok()?, nanoseconds)
}

/// Erases what the rows pointed to that were deleted.
pub struct Erase;

#[async_trait]
impl JobHandler for Erase {
    fn kind(&self) -> &'static str {
        "replay.erase"
    }

    fn max_parallel(&self) -> usize {
        1
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(3600))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        let now = slow_clock(context, Utc::now()).await.map_err(retry)?;
        erase(context, &stop, now, Work::default()).await
    }
}

/// How much `erase` does.
pub struct Work {
    pub files_per_query: usize,
    pub bytes: usize,
    /// Only these files.
    pub only: Option<Vec<String>>,
}

impl Default for Work {
    fn default() -> Self {
        Self {
            files_per_query: FILES_PER_QUERY,
            bytes: BYTES_PER_RUN,
            only: None,
        }
    }
}

#[derive(sqlx::FromRow)]
struct Note {
    location: String,
    /// For the order.
    since: DateTime<Utc>,
    changed_at: DateTime<Utc>,
    /// Data without rows and without a note has waited long enough.
    is_final: bool,
    /// Which data that is: start, end, start, end.
    unknown_parts: Vec<i64>,
}

impl Note {
    fn waiting(&self) -> Vec<Range<u64>> {
        let (parts, _) = self.unknown_parts.as_chunks();
        parts
            .iter()
            .map(|[start, end]| start.unsigned_abs()..end.unsigned_abs())
            .collect()
    }
}

/// A file that is due.
struct Due {
    note: Note,
    /// What rows point to.
    used: Vec<Range<u64>>,
    /// What deleted rows pointed to.
    removed: Vec<Range<u64>>,
}

/// Can be repeated after it failed or was dropped. The oldest notes come first.
pub async fn erase(
    context: &Context,
    stop: &CancellationToken,
    now: DateTime<Utc>,
    work: Work,
) -> Result<(), JobError> {
    check_installation(context).await.map_err(retry)?;
    let (mut bytes, mut failed) = (0, 0);
    let mut after = (DateTime::UNIX_EPOCH, String::new());
    loop {
        go_on(stop)?;
        let files = due(context, now, &work, &after).await.map_err(retry)?;
        let Some(last) = files.last() else {
            break;
        };
        after = (last.note.since, last.note.location.clone());
        for file in files {
            go_on(stop)?;
            if bytes >= work.bytes {
                tracing::warn!("more recordings to erase than fit in one run");
                return Ok(());
            }
            match erase_file(context, now, &file).await {
                Ok(size) => bytes += size,
                // One damaged file must not keep the others.
                Err(error) => {
                    let file = file.note.location;
                    tracing::error!(file, %error, "cannot erase recordings");
                    failed += 1;
                }
            }
        }
    }
    if failed > 0 {
        return Err(retry(format!("{failed} files were not erased")));
    }
    Ok(())
}

async fn due(
    context: &Context,
    now: DateTime<Utc>,
    work: &Work,
    (since, location): &(DateTime<Utc>, String),
) -> anyhow::Result<Vec<Due>> {
    // Until the end, so that no rows are between their note and their deletion.
    let _alone = store::lock_removal(context).await?;
    let notes: Vec<Note> = sqlx::query_as(
        "SELECT * FROM (SELECT location, coalesce(removed_at, unknown_since) AS since, \
         changed_at, removed_at, coalesce(is_partial AND unknown_since <= $4, false) AS is_final, \
         unknown_parts FROM recording_files) file \
         WHERE ((removed_at <= $1 AND (changed_at <= $2 OR removed_at <= $3)) OR is_final) \
         AND (since, location) > ($5, $6) AND ($7::text[] IS NULL OR location = ANY($7)) \
         ORDER BY since, location LIMIT $8",
    )
    .bind(now - MIN_AGE)
    .bind(now - REST)
    .bind(now - URGENT)
    .bind(now - UNKNOWN_AGE)
    .bind(since)
    .bind(location)
    .bind(&work.only)
    .bind(i64::try_from(work.files_per_query)?)
    .fetch_all(&context.postgres)
    .await?;
    with_ranges(context, notes).await
}

/// Someone has to hold the lock for removals.
async fn with_ranges(context: &Context, notes: Vec<Note>) -> anyhow::Result<Vec<Due>> {
    let locations: Vec<String> = notes.iter().map(|note| note.location.clone()).collect();
    let mut used = store::used_ranges(context, &locations).await?;
    let parts: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT location, range_start, range_end FROM recording_removed_ranges \
         WHERE location = ANY($1)",
    )
    .bind(&locations)
    .fetch_all(&context.postgres)
    .await?;
    let mut removed = Ranges::new();
    for (location, start, end) in parts {
        let range = start.unsigned_abs()..end.unsigned_abs();
        removed.entry(location).or_default().push(range);
    }
    let files = notes.into_iter().map(|note| Due {
        used: used.remove(&note.location).unwrap_or_default(),
        removed: removed.remove(&note.location).unwrap_or_default(),
        note,
    });
    Ok(files.collect())
}

/// Returns how much it wrote.
async fn erase_file(context: &Context, now: DateTime<Utc>, file: &Due) -> anyhow::Result<usize> {
    let location = &file.note.location;
    let size = match context.blobs.size(location).await {
        Ok(size) => size,
        // Nothing is left to erase. Playback reports what is missing.
        Err(BlobError::NotFound) => {
            forget(context, &file.note).await?;
            return Ok(0);
        }
        Err(error) => return Err(error.into()),
    };
    // Rows from a backup can point past the end of a file that was made shorter since.
    let used = cut(&file.used, size);
    let known = [&used[..], &cut(&file.removed, size)[..]].concat();
    let waiting = cut(&file.note.waiting(), size);
    let (mut written, mut unknown, mut old) = (0, gaps(&known, size), Bytes::new());
    if !used.is_empty() || !unknown.is_empty() {
        old = context.blobs.get(location, 0..size).await?;
        // Zeros are what an earlier run left.
        unknown.retain(|range| old[indexes(range)].iter().any(|byte| *byte != 0));
    }
    // Only what has waited goes. Other rows can have been lost later.
    let mut is_new = false;
    if file.note.is_final {
        unknown = without(&unknown, &waiting);
        is_new = true;
    }
    if used.is_empty() && unknown.is_empty() {
        context.blobs.delete(location).await?;
        add(&COUNTERS.files_deleted, 1);
    } else {
        let new = keep_ranges(&old, &[&used[..], &unknown[..]].concat());
        if new != old {
            written = new.len();
            context.blobs.put(location, new).await?;
            add(&COUNTERS.files_erased, 1);
        }
    }
    if unknown.is_empty() {
        // After a crash ClickHouse goes on with a delete. Its rows may still have been there,
        // and without the note nobody would erase their data.
        let is_deleting = !overlap(&file.used, &file.removed).is_empty();
        if !is_deleting || file.note.changed_at < now - DELETE_AGE {
            forget(context, &file.note).await?;
        }
        return Ok(written);
    }
    tracing::error!(file = location, "rows of recordings are missing");
    // The wait goes on for what has begun it. The rest is found again after that, and then
    // waits itself.
    let mut parts = overlap(&unknown, &waiting);
    if is_new || parts.is_empty() {
        is_new = true;
        parts.clone_from(&unknown);
    }
    // If not, all that is left waits, and `Clean` deletes the file.
    let is_partial = !used.is_empty() || !without(&unknown, &parts).is_empty();
    let parts: Vec<i64> = parts
        .iter()
        .flat_map(|range| [range.start as i64, range.end as i64])
        .collect();
    let mut transaction = context.postgres.begin().await?;
    let update = sqlx::query(
        "UPDATE recording_files SET removed_at = NULL, is_partial = $3, unknown_parts = $4, \
         unknown_since = CASE WHEN $5 THEN $6 ELSE coalesce(unknown_since, $6) END \
         WHERE location = $1 AND changed_at = $2",
    );
    let update = update.bind(location).bind(file.note.changed_at);
    let update = update.bind(is_partial).bind(parts).bind(is_new).bind(now);
    if update.execute(&mut *transaction).await?.rows_affected() > 0 {
        forget_ranges(&mut transaction, location).await?;
    }
    transaction.commit().await?;
    Ok(written)
}

/// Everything is done. If rows were deleted in the meantime, the note stays for the next
/// time.
async fn forget(context: &Context, note: &Note) -> sqlx::Result<()> {
    let mut transaction = context.postgres.begin().await?;
    let delete = sqlx::query("DELETE FROM recording_files WHERE location = $1 AND changed_at = $2");
    let delete = delete.bind(&note.location).bind(note.changed_at);
    if delete.execute(&mut *transaction).await?.rows_affected() > 0 {
        forget_ranges(&mut transaction, &note.location).await?;
    }
    transaction.commit().await
}

async fn forget_ranges(transaction: &mut PgConnection, location: &str) -> sqlx::Result<()> {
    let delete = sqlx::query("DELETE FROM recording_removed_ranges WHERE location = $1");
    delete.bind(location).execute(transaction).await?;
    Ok(())
}

/// Ranges in files, by name.
pub type Ranges = BTreeMap<String, Vec<Range<u64>>>;

fn cut(ranges: &[Range<u64>], size: u64) -> Vec<Range<u64>> {
    let ranges = ranges.iter().map(|range| range.start..range.end.min(size));
    ranges.filter(|range| range.start < range.end).collect()
}

/// What is in none of the ranges.
fn gaps(ranges: &[Range<u64>], size: u64) -> Vec<Range<u64>> {
    let mut ranges = ranges.to_vec();
    ranges.sort_unstable_by_key(|range| range.start);
    let (mut gaps, mut at) = (vec![], 0);
    for range in ranges {
        if range.start > at {
            gaps.push(at..range.start);
        }
        at = at.max(range.end);
    }
    if at < size {
        gaps.push(at..size);
    }
    gaps
}

/// What is in both. Neither has ranges that overlap.
fn overlap(some: &[Range<u64>], others: &[Range<u64>]) -> Vec<Range<u64>> {
    let pairs = some.iter().flat_map(|a| others.iter().map(move |b| (a, b)));
    let both = pairs.map(|(a, b)| a.start.max(b.start)..a.end.min(b.end));
    both.filter(|range| range.start < range.end).collect()
}

fn without(some: &[Range<u64>], others: &[Range<u64>]) -> Vec<Range<u64>> {
    let end = some.iter().map(|range| range.end).max().unwrap_or(0);
    overlap(some, &gaps(others, end))
}

fn indexes(range: &Range<u64>) -> Range<usize> {
    range.start as usize..range.end as usize
}

/// Zeros between the ranges, and nothing after them.
fn keep_ranges(old: &[u8], kept: &[Range<u64>]) -> Bytes {
    let end = kept.iter().map(|range| range.end).max().unwrap_or(0);
    let mut new = vec![0; end as usize];
    for range in kept.iter().map(indexes) {
        new[range.clone()].copy_from_slice(&old[range]);
    }
    new.into()
}

/// Looks for files without rows, and deletes those of 30 days ago.
pub struct Clean;

#[async_trait]
impl JobHandler for Clean {
    fn kind(&self) -> &'static str {
        "replay.clean_files"
    }

    fn max_parallel(&self) -> usize {
        1
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(6 * 3600))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        let now = slow_clock(context, Utc::now()).await.map_err(retry)?;
        let unknown = clean(context, &stop, now, FILES_PER_LIST).await?;
        COUNTERS.files_without_rows.store(unknown as u64, Relaxed);
        if unknown > 0 {
            tracing::warn!(unknown, "files of recordings without rows");
        }
        Ok(())
    }
}

/// Returns the number of files without rows and without a reason.
pub async fn clean(
    context: &Context,
    stop: &CancellationToken,
    now: DateTime<Utc>,
    files_per_list: usize,
) -> Result<usize, JobError> {
    check_installation(context).await.map_err(retry)?;
    let is_older = |key: &str, age| written_at(key).is_some_and(|time| time <= now - age);
    let (mut unknown, mut after) = (0, String::new());
    loop {
        go_on(stop)?;
        // First the files, then the rows: old files never get new rows.
        let files = context.blobs.list(FILE_PREFIX, &after, files_per_list);
        let mut files = files.await.map_err(retry)?;
        let count = files.len();
        let Some(last) = files.last() else {
            break;
        };
        after.clone_from(last);
        files.retain(|key| is_older(key, MIN_AGE));
        unknown += clean_page(context, stop, now, files).await?;
        if count < files_per_list {
            break;
        }
    }

    let mut after = String::new();
    loop {
        go_on(stop)?;
        let files = context
            .blobs
            .list(UNREADABLE_PREFIX, &after, files_per_list);
        let files = files.await.map_err(retry)?;
        for key in files.iter().filter(|key| is_older(key, UNKNOWN_AGE)) {
            context.blobs.delete(key).await.map_err(retry)?;
        }
        match files.last() {
            Some(last) if files.len() == files_per_list => after.clone_from(last),
            _ => return Ok(unknown),
        }
    }
}

/// Ends the wait of files that lacked some rows and have them all again. If they are lost
/// once more, they wait for 30 days from then.
async fn forget_restored(context: &Context, used: &[String]) -> anyhow::Result<()> {
    let files = {
        let _alone = store::lock_removal(context).await?;
        let notes: Vec<Note> = sqlx::query_as(
            "SELECT location, unknown_since AS since, changed_at, false AS is_final, \
             unknown_parts FROM recording_files \
             WHERE is_partial AND unknown_since IS NOT NULL AND location = ANY($1)",
        )
        .bind(used)
        .fetch_all(&context.postgres)
        .await?;
        with_ranges(context, notes).await?
    };
    for Due {
        note,
        used,
        removed,
    } in files
    {
        let size = match context.blobs.size(&note.location).await {
            Ok(size) => size,
            Err(BlobError::NotFound) => continue,
            Err(error) => return Err(error.into()),
        };
        let gaps = gaps(
            &[&cut(&used, size)[..], &cut(&removed, size)[..]].concat(),
            size,
        );
        let mut is_whole = true;
        // Others that were lost since then have not waited yet.
        for gap in overlap(&gaps, &note.waiting()) {
            let data = context.blobs.get(&note.location, gap).await?;
            is_whole &= data.iter().all(|byte| *byte == 0);
        }
        if is_whole {
            sqlx::query(
                "UPDATE recording_files SET is_partial = false, unknown_parts = '{}' \
                 WHERE location = $1 AND changed_at = $2",
            )
            .bind(&note.location)
            .bind(note.changed_at)
            .execute(&context.postgres)
            .await?;
        }
    }
    Ok(())
}

async fn clean_page(
    context: &Context,
    stop: &CancellationToken,
    now: DateTime<Utc>,
    files: Vec<String>,
) -> Result<usize, JobError> {
    #[derive(Deserialize)]
    struct Location {
        location: String,
    }
    let (Some(from), Some(to)) = (files.first(), files.last()) else {
        return Ok(0);
    };
    // Rows that others replaced still count, until ClickHouse merges them away.
    let used = context.clickhouse.statement(
        "SELECT DISTINCT location FROM replay_blocks \
         WHERE location >= {from:String} AND location <= {to:String}",
    );
    let used = used.param("from", from).param("to", to);
    let used = used.timeout(Duration::from_secs(600)).rows::<Location>();
    let used = used.await.map_err(retry)?;
    let used: HashSet<String> = used.into_iter().map(|row| row.location).collect();
    let (used, unused): (Vec<_>, Vec<_>) = files.into_iter().partition(|key| used.contains(key));

    // Someone restored the database. Not if some rows are still missing.
    forget_restored(context, &used).await.map_err(retry)?;
    sqlx::query(
        "WITH known AS (UPDATE recording_files SET unknown_since = NULL \
         WHERE NOT is_partial AND removed_at IS NOT NULL AND location = ANY($1)) \
         DELETE FROM recording_files \
         WHERE NOT is_partial AND removed_at IS NULL AND location = ANY($1)",
    )
    .bind(&used)
    .execute(&context.postgres)
    .await
    .map_err(retry)?;
    sqlx::query(
        "INSERT INTO recording_files (location, unknown_since) \
         SELECT location, $2 FROM unnest($1::text[]) location ORDER BY location \
         ON CONFLICT (location) DO UPDATE SET unknown_since = $2, is_partial = false, \
         unknown_parts = '{}' \
         WHERE recording_files.is_partial",
    )
    .bind(&unused)
    .bind(now)
    .execute(&context.postgres)
    .await
    .map_err(retry)?;
    let unknown: Vec<(String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT location, unknown_since FROM recording_files \
         WHERE unknown_since IS NOT NULL AND location = ANY($1)",
    )
    .bind(&unused)
    .fetch_all(&context.postgres)
    .await
    .map_err(retry)?;
    let mut left = 0;
    for (location, since) in unknown {
        if since > now - UNKNOWN_AGE {
            left += 1;
            continue;
        }
        go_on(stop)?;
        context.blobs.delete(&location).await.map_err(retry)?;
        add(&COUNTERS.files_deleted, 1);
        sqlx::query("DELETE FROM recording_files WHERE location = $1 AND removed_at IS NULL")
            .bind(&location)
            .execute(&context.postgres)
            .await
            .map_err(retry)?;
    }
    Ok(left)
}
