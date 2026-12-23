//! What the server does when its disk fails to store something.
//!
//! After a failed sync nobody can say what is on the disk, so the log or the store of
//! files takes nothing more, and the server ends. The container starts it again, and it
//! checks both as it opens them. If they still do not work, or it ended for this reason
//! again and again, it stays up without them: capture answers 503, so SDKs keep their
//! events, and people can still see their data. It tries again after a while.

use std::io::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use app_capture::disk_log::{Config, DiskLog, Metrics};
use app_core::blob::BlobStore;
use app_core::log::{Batch, Consumer, DurableLog, LogError, Offset, Position, Start, Stream};
use async_trait::async_trait;
use bytes::Bytes;

/// Time between two attempts to use a disk that did not work.
pub(crate) const RETRY: Duration = Duration::from_secs(30);
const LOOK: Duration = Duration::from_secs(1);

/// When the server ended because of the disk, in seconds since 1970. In `DATA_DIR`.
const ENDS: &str = "disk-errors";
/// After so many ends within this time, a restart does not help.
const MANY: usize = 3;
const PERIOD: u64 = 600;

/// The log, or nothing until it could be opened.
#[derive(Default)]
pub(crate) struct ServerLog {
    log: OnceLock<DiskLog>,
    why: Mutex<String>,
}

impl ServerLog {
    /// Why nothing is accepted.
    pub fn refusal(&self) -> Option<String> {
        match self.log.get() {
            Some(log) => log.failure(),
            None => Some(self.why()),
        }
    }

    pub fn metrics(&self) -> Option<Metrics> {
        self.log.get().map(DiskLog::metrics)
    }

    fn why(&self) -> String {
        let why = self.why.lock().unwrap_or_else(PoisonError::into_inner);
        why.clone()
    }

    fn get(&self) -> Result<&DiskLog, LogError> {
        let log = self.log.get();
        log.ok_or_else(|| LogError::Unavailable(self.why()))
    }
}

#[async_trait]
impl DurableLog for ServerLog {
    /// Whoever needs it starts after the log was opened.
    fn log_id(&self) -> &str {
        self.log.get().map_or("", |log| log.log_id())
    }

    async fn append(&self, stream: Stream, records: Vec<Bytes>) -> Result<Offset, LogError> {
        self.get()?.append(stream, records).await
    }

    async fn read(
        &self,
        stream: Stream,
        from: Offset,
        until: Option<Offset>,
        max_bytes: usize,
    ) -> Result<Batch, LogError> {
        self.get()?.read(stream, from, until, max_bytes).await
    }

    async fn wait_for(&self, stream: Stream, offset: Offset) -> Result<(), LogError> {
        self.get()?.wait_for(stream, offset).await
    }

    async fn bounds(&self, stream: Stream) -> Result<Range<Offset>, LogError> {
        self.get()?.bounds(stream).await
    }

    async fn register(
        &self,
        stream: Stream,
        consumer: Consumer,
        start: Start,
    ) -> Result<Position, LogError> {
        self.get()?.register(stream, consumer, start).await
    }

    async fn unregister(&self, stream: Stream, consumer: Consumer) -> Result<(), LogError> {
        self.get()?.unregister(stream, consumer).await
    }

    async fn reset(
        &self,
        stream: Stream,
        consumer: Consumer,
        start: Start,
    ) -> Result<Position, LogError> {
        self.get()?.reset(stream, consumer, start).await
    }

    async fn position(&self, stream: Stream, consumer: Consumer) -> Result<Position, LogError> {
        self.get()?.position(stream, consumer).await
    }

    async fn prepare(
        &self,
        stream: Stream,
        consumer: Consumer,
        end: Offset,
    ) -> Result<String, LogError> {
        self.get()?.prepare(stream, consumer, end).await
    }

    async fn commit(
        &self,
        stream: Stream,
        consumer: Consumer,
        next: Offset,
    ) -> Result<(), LogError> {
        self.get()?.commit(stream, consumer, next).await
    }
}

/// Cheap to clone.
#[derive(Clone)]
pub(crate) struct Disk {
    pub data: PathBuf,
    pub log_max_bytes: u64,
    pub log: Arc<ServerLog>,
    pub blobs: Arc<dyn BlobStore>,
}

impl Disk {
    /// The first attempt. Returns whether everything can be used.
    pub async fn start(&self) -> bool {
        let ends = recent(&self.data, now());
        if ends < MANY {
            return self.open().await;
        }
        let minutes = PERIOD / 60;
        self.refuse(format!(
            "the disk failed {ends} times within {minutes} minutes"
        ));
        false
    }

    /// Opens what is not open yet, and tries whether the disk stores anything.
    pub async fn open(&self) -> bool {
        match self.try_to_open().await {
            Ok(()) => true,
            Err(why) => {
                self.refuse(why);
                false
            }
        }
    }

    async fn try_to_open(&self) -> Result<(), String> {
        let directory = self.data.join("log");
        let config = Config::new(&directory, self.log_max_bytes);
        let log = DiskLog::open(config).await;
        let log = log.map_err(|error| format!("the log cannot be opened: {error}"))?;
        let probed = tokio::task::spawn_blocking(move || probe(&directory)).await;
        let probed = probed.map_err(std::io::Error::other).flatten();
        probed.map_err(|error| format!("the disk stores nothing: {error}"))?;
        let files = self.blobs.reopen().await;
        files.map_err(|error| format!("the files of recordings cannot be stored: {error}"))?;
        let _ = self.log.log.set(log);
        Ok(())
    }

    /// Says it once for each reason.
    fn refuse(&self, why: String) {
        let log = &self.log;
        let mut last = log.why.lock().unwrap_or_else(PoisonError::into_inner);
        if *last != why {
            tracing::error!(
                "NO EVENTS ARE ACCEPTED: {why}. Stored data can still be seen. This tries \
                 again every {} seconds",
                RETRY.as_secs()
            );
            *last = why;
        }
    }

    /// Resolves with the reason when something that was open stores nothing more.
    pub async fn fails(&self) -> String {
        loop {
            tokio::time::sleep(LOOK).await;
            if let Some(log) = self.log.log.get()
                && let Some(why) = log.failure().or_else(|| self.blobs.failure())
            {
                return why;
            }
        }
    }

    /// Remembers that the server ends because of the disk, if the disk lets it.
    pub fn note_end(&self) {
        let _ = note(&self.data, now());
    }
}

/// Creates, stores and deletes a file. A full disk is no reason to refuse to open: then
/// the log deletes what it does not need.
fn probe(directory: &Path) -> std::io::Result<()> {
    let path = directory.join(".tmp-probe");
    let work = || {
        let mut file = std::fs::File::create(&path)?;
        file.write_all(&[1; 4096])?;
        file.sync_all()?;
        std::fs::File::open(directory)?.sync_all()
    };
    let result = work();
    let removed = std::fs::remove_file(&path);
    match result {
        Err(error) if is_full(&error) => Ok(()),
        Err(error) => Err(error),
        Ok(()) => removed,
    }
}

fn is_full(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{QuotaExceeded, StorageFull};
    matches!(error.kind(), StorageFull | QuotaExceeded)
}

fn now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |time| time.as_secs())
}

fn ends(data: &Path, now: u64) -> Vec<u64> {
    let text = std::fs::read_to_string(data.join(ENDS)).unwrap_or_default();
    let times = text.lines().filter_map(|line| line.parse::<u64>().ok());
    // Also those from the future, since the clock may have been set back.
    times.filter(|time| time.abs_diff(now) < PERIOD).collect()
}

fn recent(data: &Path, now: u64) -> usize {
    ends(data, now).len()
}

fn note(data: &Path, now: u64) -> std::io::Result<()> {
    let mut times = ends(data, now);
    times.push(now);
    let lines: Vec<_> = times.iter().map(u64::to_string).collect();
    let mut file = std::fs::File::create(data.join(ENDS))?;
    file.write_all(lines.join("\n").as_bytes())?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_recent_ends_count() {
        let data = tempfile::tempdir().unwrap();
        assert_eq!(recent(data.path(), 1_000_000), 0);
        for time in [1_000_000, 1_000_100, 1_000_200] {
            note(data.path(), time).unwrap();
        }
        assert_eq!(recent(data.path(), 1_000_300), MANY);
        assert_eq!(recent(data.path(), 1_000_650), 2);
        assert_eq!(recent(data.path(), 1_002_000), 0);
        // The disk may refuse it.
        assert!(note(&data.path().join("missing"), 1).is_err());
    }

    #[test]
    fn a_probe_leaves_nothing() {
        let directory = tempfile::tempdir().unwrap();
        probe(directory.path()).unwrap();
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
        assert!(probe(&directory.path().join("missing")).is_err());
    }
}
