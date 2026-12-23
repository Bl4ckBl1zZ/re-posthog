//! What the server does when its disk fails to store something.
//!
//! After a failed sync nobody can say what is on the disk, so the log or the store of
//! files takes nothing more, and the server ends. The container starts it again, and it
//! checks both as it opens them. If they still do not work, or it ended for this reason
//! again and again, it stays up without them: capture answers 503, so SDKs keep their
//! events, and people can still see their data. It tries again after a while.
//!
//! It does the same if the log is not the one that belongs to the database, or if there
//! is none although there was one: then a volume is not mounted, or something was lost
//! or mixed up. A new, empty log would hide that. `log accept` is for when it is meant.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use anyhow::Context as _;
use app_capture::disk_log::{self, Config, DiskLog, Found, Metrics};
use app_core::blob::BlobStore;
use app_core::log::{Batch, Consumer, DurableLog, LogError, Offset, Position, Start, Stream};
use app_core::schema;
use async_trait::async_trait;
use bytes::Bytes;
use sqlx::PgPool;
use sqlx::types::Json;
use tokio_util::sync::CancellationToken;

/// Time between two attempts to use a disk that did not work.
pub(crate) const RETRY: Duration = Duration::from_secs(30);
const LOOK: Duration = Duration::from_secs(1);
/// How long a start waits for Postgres before it uses a log that exists.
const ASK: Duration = Duration::from_secs(2);
const REMEMBER: Duration = Duration::from_secs(10);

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
    /// Why the open log is not the right one.
    wrong: OnceLock<String>,
}

impl ServerLog {
    /// Why nothing is accepted.
    pub fn refusal(&self) -> Option<String> {
        match self.log.get() {
            Some(log) => log.failure().or_else(|| self.wrong.get().cloned()),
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
        if let Some(why) = self.wrong.get() {
            return Err(LogError::Unavailable(why.clone()));
        }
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
    pub owner: Owner,
}

/// The database that a log belongs to.
#[derive(Clone)]
pub(crate) struct Owner {
    pub postgres: PgPool,
    /// `LOG_NAME`
    pub name: String,
}

impl Owner {
    /// What it knows about its log.
    async fn log(&self) -> Result<Option<Expected>, sqlx::Error> {
        let row = sqlx::query_as("SELECT id, ends FROM disk_log WHERE name = $1");
        let row = row.bind(&self.name).fetch_optional(&self.postgres).await;
        match row {
            // Before the first migration.
            Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42P01") => {
                Ok(None)
            }
            row => Ok(row?.map(|(id, Json(ends))| Expected { id, ends })),
        }
    }

    async fn set(&self, id: &str, ends: &Ends) -> Result<(), sqlx::Error> {
        let set = "INSERT INTO disk_log (name, id, ends) VALUES ($1, $2, $3)
             ON CONFLICT (name) DO UPDATE SET id = $2, ends = $3,
                 since = CASE WHEN disk_log.id = $2 THEN disk_log.since ELSE now() END
             WHERE (disk_log.id, disk_log.ends) <> ($2, $3)";
        let set = sqlx::query(set).bind(&self.name).bind(id);
        set.bind(Json(ends)).execute(&self.postgres).await?;
        Ok(())
    }
}

/// The end of each stream, by name.
type Ends = BTreeMap<String, u64>;

#[derive(Debug, Clone)]
struct Expected {
    id: String,
    ends: Ends,
}

async fn ends_of(log: &DiskLog) -> Result<Ends, LogError> {
    let mut ends = Ends::new();
    for stream in log.metrics().streams {
        let stream = stream.stream;
        ends.insert(stream.name().to_owned(), log.bounds(stream).await?.end);
    }
    Ok(ends)
}

/// Whether the log has everything that the database saw in it. Not asked of a restored
/// one, which is older on purpose.
fn check_age(id: Option<&str>, ends: &Ends, expected: Option<&Expected>) -> Result<(), String> {
    let Some(expected) = expected.filter(|expected| Some(&*expected.id) == id) else {
        return Ok(());
    };
    let missing = expected.ends.iter().map(|(stream, end)| {
        // One that this version does not know.
        let now = ends.get(stream).unwrap_or(end);
        end.saturating_sub(*now)
    });
    let missing: u64 = missing.sum();
    if missing == 0 {
        return Ok(());
    }
    Err(format!(
        "THE LOG IS TOO OLD: at least {missing} records that it had are not in it, so this is \
         an older copy of it. Put the newest one in its place. {ACCEPT}"
    ))
}

/// Whether the log may be used. `expected` is what the database says.
fn check(found: &Found, expected: Option<&Expected>, directory: &Path) -> Result<(), String> {
    let Some(Expected { id: expected, .. }) = expected else {
        return Ok(());
    };
    // A restored log gets a new id, and says where it is from.
    if [&found.id, &found.copy_of].contains(&&Some(expected.clone())) {
        return Ok(());
    }
    let id = found.id.as_deref().unwrap_or("without an id");
    Err(format!(
        "the log in {} is another one ({id}) than the one of this database ({expected}). \
         Look whether the right volume is mounted. {ACCEPT}",
        directory.display()
    ))
}

const ACCEPT: &str = "If you want to go on with what is there, and give up events that were \
     not processed yet, run `/analytics log accept` in the container of the app";

/// What shows that there was a log, if there is none.
fn traces(data: &Path) -> std::io::Result<Vec<String>> {
    let mut found = vec![];
    let entries = match std::fs::read_dir(data) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(found),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // Such as those of a restore that was interrupted.
        let is_log = name.starts_with("log.") || name.starts_with(".new-log");
        // Both are used only after the log was opened.
        let is_used = ["blobs", "ingest"].contains(&name.as_str())
            && std::fs::read_dir(entry.path())?.next().is_some();
        if is_log || is_used {
            found.push(name);
        }
    }
    found.sort();
    Ok(found)
}

/// For `log accept`: what is in the data directory belongs to the database from now on,
/// and if there is no log, a new one is made. Returns its id.
pub async fn accept(config: &app_core::config::Config) -> anyhow::Result<String> {
    let postgres = PgPool::connect(&config.database_url.0).await;
    let postgres = postgres.context("cannot connect to DATABASE_URL")?;
    schema::migrate_postgres(&postgres).await?;
    let settings = Config::new(config.data_dir.join("log"), config.log_max_bytes);
    let log = DiskLog::open(settings).await?;
    let name = config.log_name.clone();
    let ends = ends_of(&log).await?;
    Owner { postgres, name }.set(log.log_id(), &ends).await?;
    Ok(log.log_id().to_owned())
}

/// What came of an attempt to open everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opened {
    Yes,
    /// Postgres has to answer first, which can be soon.
    Waits,
    No,
}

enum Refusal {
    Waits(String),
    No(String),
}

impl From<String> for Refusal {
    fn from(why: String) -> Self {
        Self::No(why)
    }
}

impl Disk {
    /// The first attempt.
    pub async fn start(&self) -> Opened {
        let ends = recent(&self.data, now());
        if ends < MANY {
            return self.open().await;
        }
        let minutes = PERIOD / 60;
        self.refuse(format!(
            "the disk failed {ends} times within {minutes} minutes"
        ));
        Opened::No
    }

    /// Opens what is not open yet, and tries whether the disk stores anything.
    pub async fn open(&self) -> Opened {
        match self.try_to_open().await {
            Ok(()) => Opened::Yes,
            Err(Refusal::Waits(why)) => {
                self.refuse(why);
                Opened::Waits
            }
            Err(Refusal::No(why)) => {
                self.refuse(why);
                Opened::No
            }
        }
    }

    async fn try_to_open(&self) -> Result<(), Refusal> {
        let directory = self.data.join("log");
        let cannot = |error: &dyn std::fmt::Display| format!("the log cannot be opened: {error}");
        let found = disk_log::find(&directory).map_err(|error| cannot(&error))?;
        let expected = tokio::time::timeout(ASK, self.owner.log()).await;
        let expected = expected.ok().and_then(Result::ok);
        let mut config = Config::new(&directory, self.log_max_bytes);
        config.create = false;
        match (&found, &expected) {
            (Some(found), Some(expected)) => check(found, expected.as_ref(), &directory)?,
            // `belongs` asks again.
            (Some(_), None) => {}
            (None, None) => {
                let why = "there is no log yet, and Postgres does not answer, so nobody knows \
                     whether there should be one";
                return Err(Refusal::Waits(why.into()));
            }
            (None, Some(expected)) => {
                let traces = traces(&self.data).map_err(|error| cannot(&error))?;
                let mut signs = vec![];
                if let Some(Expected { id, .. }) = expected {
                    signs.push(format!("the database knows the log {id}"));
                }
                if !traces.is_empty() {
                    let (traces, data) = (traces.join(", "), self.data.display());
                    signs.push(format!("{data} has {traces}"));
                }
                if !signs.is_empty() {
                    let (signs, directory) = (signs.join(" and "), directory.display());
                    return Err(Refusal::No(format!(
                        "THE LOG IS MISSING: there is none in {directory}, but there was one, \
                         since {signs}. Look whether the volume is mounted, and whether \
                         {directory} was moved. {ACCEPT}"
                    )));
                }
                config.create = true;
            }
        }
        let log = DiskLog::open(config).await;
        let log = log.map_err(|error| cannot(&error))?;
        let ends = ends_of(&log).await.map_err(|error| cannot(&error))?;
        let id = found.as_ref().and_then(|found| found.id.as_deref());
        check_age(id, &ends, expected.flatten().as_ref())?;
        let probed = tokio::task::spawn_blocking(move || probe(&directory)).await;
        let probed = probed.map_err(std::io::Error::other).flatten();
        probed.map_err(|error| format!("the disk stores nothing: {error}"))?;
        let files = self.blobs.reopen().await;
        files.map_err(|error| format!("the files of recordings cannot be stored: {error}"))?;
        let _ = self.log.log.set(log);
        Ok(())
    }

    /// Whether the open log belongs to the database, which is up to date now. It is
    /// remembered there if it has none yet.
    pub async fn belongs(&self) -> anyhow::Result<bool> {
        let Some(log) = self.log.log.get() else {
            return Ok(false);
        };
        let directory = self.data.join("log");
        let expected = self.owner.log().await?;
        let found = Found {
            id: Some(log.log_id().to_owned()),
            copy_of: disk_log::find(&directory)?.and_then(|found| found.copy_of),
        };
        let ends = ends_of(log).await?;
        let checked = check(&found, expected.as_ref(), &directory);
        if let Err(why) =
            checked.and_then(|()| check_age(Some(log.log_id()), &ends, expected.as_ref()))
        {
            let _ = self.log.wrong.set(why);
            return Ok(false);
        }
        self.owner.set(log.log_id(), &ends).await?;
        Ok(true)
    }

    /// Tells the database from time to time how far the log is, and once more at the end.
    pub async fn remember(&self, stop: CancellationToken) -> anyhow::Result<()> {
        let mut last = None;
        loop {
            let waited = stop.run_until_cancelled(tokio::time::sleep(REMEMBER)).await;
            if let Some(log) = self.log.log.get()
                && let Ok(ends) = ends_of(log).await
                && last.as_ref() != Some(&ends)
            {
                // If Postgres is away, the next time will do.
                let set = self.owner.set(log.log_id(), &ends);
                if matches!(tokio::time::timeout(ASK, set).await, Ok(Ok(()))) {
                    last = Some(ends);
                }
            }
            if waited.is_none() {
                return Ok(());
            }
        }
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

    /// Resolves with the reason when something that was open stores nothing more, or was
    /// the wrong one.
    pub async fn fails(&self) -> String {
        loop {
            tokio::time::sleep(LOOK).await;
            if self.log.log.get().is_some()
                && let Some(why) = self.log.refusal().or_else(|| self.blobs.failure())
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
    fn a_log_belongs_to_one_database() {
        let found = |id: Option<&str>, copy_of: Option<&str>| Found {
            id: id.map(str::to_owned),
            copy_of: copy_of.map(str::to_owned),
        };
        let is_ok = |found, expected: Option<&str>| {
            let expected = expected.map(|id| Expected {
                id: id.to_owned(),
                ends: Ends::new(),
            });
            check(&found, expected.as_ref(), Path::new("/data/log")).is_ok()
        };
        assert!(is_ok(found(Some("a"), None), None));
        assert!(is_ok(found(Some("a"), Some("b")), Some("a")));
        // Restored, before and after it was opened.
        assert!(is_ok(found(None, Some("a")), Some("a")));
        assert!(is_ok(found(Some("b"), Some("a")), Some("a")));
        assert!(!is_ok(found(Some("b"), Some("c")), Some("a")));
        assert!(!is_ok(found(None, None), Some("a")));

        let ends = |ends: [u64; 2]| -> Ends {
            let names = ["events", "replay"].map(str::to_owned);
            names.into_iter().zip(ends).collect()
        };
        let expected = Expected {
            id: "a".into(),
            ends: ends([5, 2]),
        };
        let is_new = |id, now| check_age(id, &ends(now), Some(&expected)).is_ok();
        assert!(is_new(Some("a"), [5, 2]) && is_new(Some("a"), [6, 9]));
        assert!(!is_new(Some("a"), [9, 1]) && !is_new(Some("a"), [4, 2]));
        // A restored one.
        assert!(is_new(Some("b"), [0, 0]) && is_new(None, [0, 0]));
    }

    #[test]
    fn a_missing_log_leaves_traces() {
        let data = tempfile::tempdir().unwrap();
        let path = |name| data.path().join(name);
        assert!(traces(&path("missing")).unwrap().is_empty());
        for name in ["blobs", "ingest", "log", "lost+found"] {
            std::fs::create_dir(path(name)).unwrap();
        }
        std::fs::write(path("installation"), "x").unwrap();
        assert!(traces(data.path()).unwrap().is_empty());
        std::fs::write(path("blobs/1"), "x").unwrap();
        std::fs::create_dir(path("log.before-20261223")).unwrap();
        assert_eq!(
            traces(data.path()).unwrap(),
            ["blobs", "log.before-20261223"]
        );
    }

    #[test]
    fn a_probe_leaves_nothing() {
        let directory = tempfile::tempdir().unwrap();
        probe(directory.path()).unwrap();
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
        assert!(probe(&directory.path().join("missing")).is_err());
    }
}
