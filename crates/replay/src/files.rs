//! Removes data from files when it is no longer needed.
//!
//! - Rows were deleted on purpose: whoever did it noted the file in `recording_files`.
//!   A day later, the hourly job [`Erase`] deletes the file, or writes it again under
//!   the same key with zeros in place of what no row points to. Zeros at the end are
//!   left out. So the data of a deleted or expired recording is gone within 7 days.
//! - A file has no rows and no note: a crash left it, or the database was lost and the
//!   files are the only copy. [`Clean`] notes when it first saw that, and deletes the
//!   file only 30 days later. The metric `files_without_rows` tells how many there are.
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
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::jobs::{go_on, retry};
use crate::metrics::{COUNTERS, add};
use crate::store::{self, FILE_PREFIX};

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

/// The rest is for the next hour. Enough for 48 GB a day.
const BYTES_PER_RUN: usize = 2 << 30;

const FILES_PER_LIST: usize = 10_000;
/// Their names have to fit in a URL.
const FILES_PER_QUERY: usize = 200;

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
        erase(context, &stop, Utc::now(), Work::default()).await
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
    reason: String,
    since: DateTime<Utc>,
    changed_at: DateTime<Utc>,
    rows_left: i64,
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
        let Some((last, _)) = files.last() else {
            break;
        };
        after = (last.since, last.location.clone());
        for (note, used) in files {
            go_on(stop)?;
            if bytes >= work.bytes {
                tracing::warn!("more recordings to erase than fit in one run");
                return Ok(());
            }
            match erase_file(context, now, &note, &used).await {
                Ok(size) => bytes += size,
                // One damaged file must not keep the others.
                Err(error) => {
                    tracing::error!(file = note.location, %error, "cannot erase recordings");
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

/// Files that are due, with the ranges in use.
async fn due(
    context: &Context,
    now: DateTime<Utc>,
    work: &Work,
    (since, location): &(DateTime<Utc>, String),
) -> anyhow::Result<Vec<(Note, Vec<Range<usize>>)>> {
    // Until the end, so that no rows are between their note and their deletion.
    let _alone = store::lock_removal(context).await?;
    let notes: Vec<Note> = sqlx::query_as(
        "SELECT location, reason, since, changed_at, rows_left FROM recording_files \
         WHERE ((reason = 'removed' AND since <= $1 AND (changed_at <= $2 OR since <= $3)) \
         OR (reason = 'unknown' AND rows_left > 0 AND since <= $4)) \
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
    let locations = notes.iter().map(|note| note.location.clone()).collect();
    let mut used = store::used_ranges(context, locations).await?;
    let with_ranges = notes.into_iter().map(|note| {
        let used = used.remove(&note.location).unwrap_or_default();
        (note, used)
    });
    Ok(with_ranges.collect())
}

/// Returns how much it wrote.
async fn erase_file(
    context: &Context,
    now: DateTime<Utc>,
    note: &Note,
    used: &[Range<usize>],
) -> anyhow::Result<usize> {
    // If rows were deleted in the meantime, the note stays for the next time.
    if note.reason == "removed" && (used.len() as i64) < note.rows_left {
        tracing::error!(file = note.location, "rows of recordings are missing");
        sqlx::query(
            "UPDATE recording_files SET reason = 'unknown', since = $3 \
             WHERE location = $1 AND changed_at = $2",
        )
        .bind(&note.location)
        .bind(note.changed_at)
        .bind(now)
        .execute(&context.postgres)
        .await?;
        return Ok(0);
    }
    let size = used.iter().map(|range| range.end).max().unwrap_or(0);
    if size == 0 {
        context.blobs.delete(&note.location).await?;
        add(&COUNTERS.files_deleted, 1);
    } else {
        match context.blobs.get(&note.location, 0..size as u64).await {
            Ok(old) => {
                let new = keep_ranges(&old, used);
                context.blobs.put(&note.location, new).await?;
                add(&COUNTERS.files_erased, 1);
            }
            // Nothing is left to erase. Playback reports what is missing.
            Err(BlobError::NotFound) => {}
            Err(error) => return Err(error.into()),
        }
    }
    sqlx::query("DELETE FROM recording_files WHERE location = $1 AND changed_at = $2")
        .bind(&note.location)
        .bind(note.changed_at)
        .execute(&context.postgres)
        .await?;
    Ok(size)
}

fn keep_ranges(old: &[u8], used: &[Range<usize>]) -> Bytes {
    let mut new = vec![0; old.len()];
    for range in used {
        new[range.clone()].copy_from_slice(&old[range.clone()]);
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
        let unknown = clean(context, &stop, Utc::now(), FILES_PER_LIST).await?;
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
    sqlx::query(
        "DELETE FROM recording_files \
         WHERE reason = 'unknown' AND rows_left = 0 AND location = ANY($1)",
    )
    .bind(&used)
    .execute(&context.postgres)
    .await
    .map_err(retry)?;
    sqlx::query(
        "INSERT INTO recording_files (location, reason, since, changed_at) \
         SELECT location, 'unknown', $2, $2 FROM unnest($1::text[]) location ORDER BY location \
         ON CONFLICT DO NOTHING",
    )
    .bind(&unused)
    .bind(now)
    .execute(&context.postgres)
    .await
    .map_err(retry)?;
    let unknown: Vec<(String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT location, since FROM recording_files \
         WHERE reason = 'unknown' AND location = ANY($1)",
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
        sqlx::query("DELETE FROM recording_files WHERE location = $1")
            .bind(&location)
            .execute(&context.postgres)
            .await
            .map_err(retry)?;
    }
    Ok(left)
}

/// Ranges in use, by file.
pub type Used = BTreeMap<String, Vec<Range<usize>>>;
