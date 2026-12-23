//! What nobody can read any more: records of the log in `ingest/unreadable`, and the rest of
//! damaged files of events that were set aside. It is kept for a while, so that somebody can repair it,
//! and then deleted, because it can hold personal data. Records of a newer version of the
//! server are never here: ingestion stops at them, or their file waits.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
use std::time::Duration;

use app_core::context::Context;
use app_core::jobs::{JobError, JobHandler};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::parked::{DAMAGED, FOLDERS};

const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const FOLDER: &str = "ingest/unreadable";

/// Files with events that cannot be read. They are deleted 30 days after they were found.
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct Unreadable {
    pub files: u64,
    pub bytes: u64,
    /// When the first of them was found.
    pub since: DateTime<Utc>,
    /// When the first of them is deleted.
    pub deleted_at: DateTime<Utc>,
}

pub fn directory(context: &Context) -> PathBuf {
    context.config.data_dir.join(FOLDER)
}

struct File {
    path: PathBuf,
    bytes: u64,
    found: DateTime<Utc>,
}

fn files(data_dir: &Path) -> std::io::Result<Vec<File>> {
    use std::io::ErrorKind::NotFound;
    let mut found = vec![];
    let folders = FOLDERS.iter().map(|folder| (*folder, Some(DAMAGED)));
    for (folder, ending) in folders.chain([(FOLDER, None)]) {
        let entries = match std::fs::read_dir(data_dir.join(folder)) {
            Err(error) if error.kind() == NotFound => continue,
            entries => entries?,
        };
        for entry in entries {
            let path = entry?.path();
            if ending.is_some_and(|ending| path.extension() != Some(ending.as_ref())) {
                continue;
            }
            let about = match std::fs::metadata(&path) {
                Err(error) if error.kind() == NotFound => continue,
                about => about?,
            };
            found.push(File {
                path,
                bytes: about.len(),
                found: about.modified()?.into(),
            });
        }
    }
    Ok(found)
}

/// `None` if there is nothing of that kind.
pub fn unreadable(data_dir: &Path) -> std::io::Result<Option<Unreadable>> {
    let files = files(data_dir)?;
    let since = files.iter().map(|file| file.found).min();
    Ok(since.map(|since| Unreadable {
        files: files.len() as u64,
        bytes: files.iter().map(|file| file.bytes).sum(),
        since,
        deleted_at: since + KEEP,
    }))
}

fn delete_old(data_dir: &Path, now: DateTime<Utc>) -> std::io::Result<()> {
    for file in files(data_dir)? {
        if file.found + KEEP < now {
            std::fs::remove_file(&file.path)?;
            let (path, bytes) = (file.path, file.bytes);
            tracing::warn!(?path, bytes, "deleted events that could not be read");
        }
    }
    Ok(())
}

/// Says each day what there is, and deletes what is old.
pub struct Forget;

#[async_trait]
impl JobHandler for Forget {
    fn kind(&self) -> &'static str {
        "ingest.forget_unreadable"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(60 * 60))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        /// Day of the last message.
        static SAID: AtomicI64 = AtomicI64::new(0);
        let data_dir = context.config.data_dir.clone();
        let work = move || {
            let now = Utc::now();
            delete_old(&data_dir, now)?;
            let left = unreadable(&data_dir)?;
            let today = now.timestamp() / 86_400;
            if let Some(left) = left
                && SAID.swap(today, Relaxed) != today
            {
                tracing::warn!(
                    files = left.files,
                    bytes = left.bytes,
                    since = %left.since,
                    deleted_at = %left.deleted_at,
                    "events cannot be read, and their files are deleted 30 days after they were \
                     found: see \"Events that cannot be read\" in docs/operations.md"
                );
            }
            Ok(())
        };
        let result = tokio::task::spawn_blocking(work).await;
        let result = result.unwrap_or_else(|error| Err(std::io::Error::other(error)));
        result.map_err(|error| JobError::Retry(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_files_are_counted_and_only_old_ones_deleted() {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path();
        assert_eq!(unreadable(data).unwrap(), None);
        let now = Utc::now();
        for (name, days) in [
            ("ingest/unreadable/old", 31),
            ("ingest/unreadable/new", 29),
            ("ingest/parked/old.damaged", 31),
            ("ingest/waiting/new.damaged", 28),
            // Waits for its project, or for a newer version.
            ("ingest/parked/good", 400),
        ] {
            let path = data.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "12345").unwrap();
            let time = now - Duration::from_secs(days * 86_400);
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(time.into()).unwrap();
        }
        assert_eq!(unreadable(data).unwrap().unwrap().files, 4);
        delete_old(data, now).unwrap();
        let left = unreadable(data).unwrap().unwrap();
        assert_eq!((left.files, left.bytes), (2, 10));
        assert_eq!((now - left.since).num_days(), 29);
        assert_eq!(left.deleted_at - left.since, chrono::TimeDelta::days(30));
        for (name, is_there) in [
            ("ingest/unreadable/old", false),
            ("ingest/unreadable/new", true),
            ("ingest/parked/old.damaged", false),
            ("ingest/waiting/new.damaged", true),
            ("ingest/parked/good", true),
        ] {
            assert_eq!(data.join(name).exists(), is_there, "{name}");
        }
    }
}
