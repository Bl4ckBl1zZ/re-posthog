//! The [`DurableLog`] on disk.
//!
//! # Files
//! ```text
//! lock                    held while a process has the log open
//! id                      the log id
//! copy-of                 only in a copy: the id of the log it was made from
//! streams                 format version, and the streams that exist, so that
//!                         a missing one is noticed
//! events/positions        consumer positions, twice
//! events/end              end of the stream
//! events/<offset>-<marker>.seg
//! replay/...
//! ```
//!
//! See `record` for the format of a segment, `positions` for the two small files,
//! and `recovery` for what happens after a crash.
//!
//! Each file has a checksum. The version is the first word of `streams`. This code
//! keeps streams, consumers and files that it does not know, so that a version can
//! add some and the one before it can still open the log.
//!
//! # Backups
//! Segments are only appended to, and the other files are small. So a copy is good
//! if the process stood still meanwhile, or if all files are from one snapshot.
//! A copied segment may have more records than the copied `end`. Hard links are
//! fine for segments: a log that is opened makes its own copy of a file before it
//! writes to it, which needs up to one segment of disk space. The files that change
//! (`positions`, `end`, the newest segment) should be real copies, because a log
//! that is already running goes on writing to them.
//!
//! In the copy, rename `id` to `copy-of`. A copy that is opened as a log then gets a
//! new id. It must, since it gives its next offsets to other records, and ClickHouse
//! may know the old tokens for them. [`reset_to_copy`] uses `copy-of` to refuse the
//! copy of another log. A log that stays in place keeps its id.
//!
//! # Threads
//! Each stream has a writer, which owns the end of the log, and a keeper, which
//! owns the positions. Both keep going when a caller gives up. Reads run on
//! Tokio's blocking threads.
//!
//! # Limits
//! - Commits overwrite blocks that exist, so they and opening work on a full ext4,
//!   XFS or tmpfs. But a block that another file shares needs a new one: after a
//!   copy with `cp --reflink` (the default of `cp` on XFS and Btrfs), or a snapshot
//!   of the file system. Btrfs and ZFS always write to new blocks. There, commits
//!   and opening can fail on a full disk.
//! - Retention counts the time that a process has the log open, not the clock. So
//!   records are kept longer if the app was stopped.
//! - If the power fails and the last group commit is damaged by something else at
//!   the same time, and the end file did not reach the disk (at most about 30
//!   seconds, or 1 second after the last append), that damage looks like a write
//!   that never finished.

mod copy;
mod fs;
mod keeper;
mod metrics;
mod patience;
mod positions;
mod record;
mod recovery;
mod stream;
#[cfg(test)]
mod tests;
mod writer;

use std::io::{self, ErrorKind};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use app_core::log::{
    Batch, Consumer, DurableLog, LogError, MAX_RECORD_BYTES, Offset, Position, Start, Stream,
};
use async_trait::async_trait;
use bytes::Bytes;
use tokio::sync::oneshot;

pub use copy::{read_id, reset_to_copy};
use fs::{Dir, Disk, File, Fs, read_full, write_all};
use keeper::{Job, Keeper};
pub use metrics::{ConsumerMetrics, LATENCY_BOUNDS_US, Latency, Level, Metrics, StreamMetrics};
use record::HEADER;
use stream::{Failure, Shared};
use writer::{Append, Writer};

const GB: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Config {
    /// Created if it does not exist. Must be on a local disk.
    pub dir: PathBuf,
    /// Streams to open, each with its own limits, so that one cannot fill the
    /// space of another.
    pub streams: Vec<(Stream, Limits)>,
    /// A new segment starts after this many bytes. Segments are deleted whole.
    pub segment_bytes: u64,
    /// A new segment starts after this time, at the next append.
    pub segment_age: Duration,
    /// Appends that wait for the disk may use this much memory per stream. More
    /// fail with `Full`. A single append may be larger if nothing else waits.
    pub queue_bytes: u64,
    /// While a file is missing or the disk fails to read it, reads fail with `Io` for
    /// this long. After that, the records count as lost.
    pub read_patience: Duration,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Total size of the segments. Should be several times `segment_bytes`.
    pub max_bytes: u64,
    /// Appends stop when the disk has less than this left. Give less important
    /// streams a higher value, so that they stop first.
    pub min_free_bytes: u64,
    /// Keep records at least this long after all consumers have passed them, to
    /// process them again if ClickHouse is restored from a backup. Should be longer
    /// than the time between backups. New records are more important: if there is
    /// no room for them, consumed ones are deleted earlier.
    pub retention: Duration,
}

impl Config {
    /// Events and replay each get two fifths of `max_bytes`, logs and traces one.
    pub fn new(dir: impl Into<PathBuf>, max_bytes: u64) -> Self {
        let retention = Duration::from_secs(48 * 60 * 60);
        let share = max_bytes / 5;
        let max_bytes = share * 2;
        let events = Limits {
            max_bytes,
            min_free_bytes: GB,
            retention,
        };
        let replay = Limits {
            max_bytes,
            min_free_bytes: 3 * GB,
            retention,
        };
        let logs = Limits {
            max_bytes: share,
            min_free_bytes: 5 * GB,
            retention,
        };
        Self {
            dir: dir.into(),
            streams: vec![
                (Stream::Events, events),
                (Stream::Replay, replay),
                (Stream::Logs, logs),
            ],
            // Small enough that a full log can free space step by step.
            segment_bytes: (share / 8).min(64 * 1024 * 1024),
            segment_age: Duration::from_secs(60 * 60),
            queue_bytes: 64 * 1024 * 1024,
            read_patience: Duration::from_secs(5 * 60),
        }
    }
}

struct StreamLog {
    shared: Arc<Shared>,
    /// `None` only while closing.
    appends: Option<mpsc::Sender<Append>>,
    jobs: Option<mpsc::Sender<Job>>,
    threads: Vec<JoinHandle<()>>,
}

impl Drop for StreamLog {
    fn drop(&mut self) {
        self.appends = None;
        self.jobs = None;
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// Dropping it waits until running writes are done, which can take as long as a
/// sync.
pub struct DiskLog {
    id: String,
    failure: Arc<Failure>,
    queue_bytes: u64,
    streams: Vec<StreamLog>,
    /// The last field, so it is released after the threads have stopped.
    _lock: Box<dyn Send + Sync>,
}

impl DiskLog {
    /// Opens or creates a log. Reads the last segment of each stream.
    pub async fn open(config: Config) -> Result<Self, LogError> {
        blocking(move || Self::open_on(&Disk, &config)).await
    }

    fn open_on(fs: &dyn Fs, config: &Config) -> Result<Self, LogError> {
        let root = &std::path::absolute(&config.dir)?;
        create_root(fs, root)?;
        let lock = fs.lock(&root.join("lock")).map_err(|error| {
            let message = match error.kind() {
                ErrorKind::WouldBlock => format!("another process uses the log in {root:?}"),
                _ => format!("cannot lock the log in {root:?}: {error}"),
            };
            io::Error::new(error.kind(), message)
        })?;
        let names = fs.list(root)?.unwrap_or_default();
        let is_ours = |name: &str| {
            let mut streams = config.streams.iter().map(|(stream, _)| stream.name());
            [ID, COPY_OF, STREAMS].contains(&name) || streams.any(|stream| stream == name)
        };
        recovery::renew_names(&*fs.open_dir(root)?, names, is_ours)?;
        fs.open_dir(root)?.sync()?;
        open_streams_file(fs, root, config)?;
        let id = open_id(fs, root)?;
        // The last process may have stopped just before it synced these names.
        fs.open_dir(root)?.sync()?;
        let failure = Arc::new(Failure::default());
        let mut streams = Vec::new();
        for &(stream, limits) in &config.streams {
            let failure = Arc::clone(&failure);
            let opened = recovery::open_stream(fs, root, stream, config, limits, failure)?;
            streams.push(StreamLog::start(opened, config, &id)?);
        }
        Ok(Self {
            id,
            failure,
            queue_bytes: config.queue_bytes,
            streams,
            _lock: lock,
        })
    }

    /// Why nothing is stored any more, until the log is opened again.
    pub fn failure(&self) -> Option<String> {
        self.failure.get().map(str::to_owned)
    }

    /// Cheap, but asks the file system for its free space.
    pub fn metrics(&self) -> Metrics {
        Metrics {
            refuses_writes: self.failure(),
            streams: self.streams.iter().map(|s| s.shared.metrics()).collect(),
        }
    }

    fn stream(&self, stream: Stream) -> Result<&StreamLog, LogError> {
        let mut streams = self.streams.iter();
        let found = streams.find(|log| log.shared.stream == stream);
        found.ok_or_else(|| {
            let message = format!("the log has no stream {}", stream.name());
            io::Error::new(ErrorKind::Unsupported, message).into()
        })
    }

    fn unavailable(&self) -> LogError {
        let why = self.failure.get().unwrap_or("the writer has stopped");
        LogError::Unavailable(why.to_owned())
    }
}

impl StreamLog {
    fn start(opened: recovery::Opened, config: &Config, id: &str) -> io::Result<Self> {
        let recovery::Opened {
            shared,
            positions,
            stored,
            end_file,
            kept: _,
        } = opened;
        let (appends, append_queue) = mpsc::channel();
        let (jobs, job_queue) = mpsc::channel();
        let mut this = Self {
            shared: Arc::clone(&shared),
            appends: Some(appends),
            jobs: Some(jobs),
            threads: Vec::new(),
        };
        let writer = Writer {
            shared: Arc::clone(&shared),
            segment_bytes: config.segment_bytes,
            segment_age: config.segment_age,
            end_file,
            active: None,
            buffer: Vec::new(),
        };
        let keeper = Keeper {
            shared,
            id: id.to_owned(),
            file: positions,
            consumers: stored.consumers,
            uncertain: false,
        };
        let name = |role| format!("log-{}-{role}", this.shared.stream.name());
        let names = (name("writer"), name("keeper"));
        let thread = std::thread::Builder::new().name(names.0);
        this.threads
            .push(thread.spawn(move || writer.run(&append_queue))?);
        let thread = std::thread::Builder::new().name(names.1);
        this.threads
            .push(thread.spawn(move || keeper.run(&job_queue))?);
        Ok(this)
    }

    /// Queues the call before the first await, so calls happen in the order in
    /// which they were made, also when they are dropped.
    async fn ask<T: Send + 'static>(
        &self,
        call: impl FnOnce(&mut Keeper) -> Result<T, LogError> + Send + 'static,
    ) -> Result<T, LogError> {
        let stopped = || io::Error::other("the thread for log positions has stopped");
        let (reply, answer) = oneshot::channel();
        let job: Job = Box::new(move |keeper| {
            let _ = reply.send(call(keeper));
        });
        let jobs = self.jobs.as_ref().ok_or_else(stopped)?;
        jobs.send(job).map_err(|_| stopped())?;
        answer.await.map_err(|_| stopped())?
    }
}

#[async_trait]
impl DurableLog for DiskLog {
    fn log_id(&self) -> &str {
        &self.id
    }

    async fn append(&self, stream: Stream, records: Vec<Bytes>) -> Result<Offset, LogError> {
        let max = MAX_RECORD_BYTES;
        if let Some(size) = records.iter().map(Bytes::len).find(|&size| size > max) {
            return Err(LogError::TooLarge { size, max });
        }
        let log = self.stream(stream)?;
        if records.is_empty() {
            return Ok(log.shared.state().end);
        }
        if self.failure.get().is_some() {
            return Err(self.unavailable());
        }
        let bytes = records.iter().map(|r| (HEADER + r.len()) as u64).sum();
        let counters = &log.shared.counters;
        let waiting = counters.queued_bytes.fetch_add(bytes, Relaxed);
        let (reply, answer) = oneshot::channel();
        // Takes the bytes out of the queue again when it is dropped.
        let append = Append {
            records,
            bytes,
            reply,
            shared: Arc::clone(&log.shared),
        };
        if waiting > 0 && waiting + bytes > self.queue_bytes {
            counters.rejected_appends.fetch_add(1, Relaxed);
            return Err(LogError::Full);
        }
        let appends = log.appends.as_ref().ok_or_else(|| self.unavailable())?;
        appends.send(append).map_err(|_| self.unavailable())?;
        answer.await.map_err(|_| self.unavailable())?
    }

    async fn read(
        &self,
        stream: Stream,
        from: Offset,
        until: Option<Offset>,
        max_bytes: usize,
    ) -> Result<Batch, LogError> {
        let shared = Arc::clone(&self.stream(stream)?.shared);
        blocking(move || shared.read(from, until, max_bytes)).await
    }

    async fn wait_for(&self, stream: Stream, offset: Offset) -> Result<(), LogError> {
        let mut end = self.stream(stream)?.shared.end.subscribe();
        let result = end.wait_for(|&end| end > offset).await;
        result.map(|_| ()).map_err(|_| self.unavailable())
    }

    async fn bounds(&self, stream: Stream) -> Result<Range<Offset>, LogError> {
        let state = self.stream(stream)?.shared.state();
        Ok(state.first..state.end)
    }

    async fn register(
        &self,
        stream: Stream,
        consumer: Consumer,
        start: Start,
    ) -> Result<Position, LogError> {
        let log = self.stream(stream)?;
        log.ask(move |keeper| keeper.register(consumer, start))
            .await
    }

    async fn unregister(&self, stream: Stream, consumer: Consumer) -> Result<(), LogError> {
        let log = self.stream(stream)?;
        log.ask(move |keeper| keeper.unregister(consumer)).await
    }

    async fn reset(
        &self,
        stream: Stream,
        consumer: Consumer,
        start: Start,
    ) -> Result<Position, LogError> {
        let log = self.stream(stream)?;
        log.ask(move |keeper| keeper.reset(consumer, start)).await
    }

    async fn position(&self, stream: Stream, consumer: Consumer) -> Result<Position, LogError> {
        let log = self.stream(stream)?;
        log.ask(move |keeper| keeper.position(consumer)).await
    }

    async fn prepare(
        &self,
        stream: Stream,
        consumer: Consumer,
        end: Offset,
    ) -> Result<String, LogError> {
        let log = self.stream(stream)?;
        log.ask(move |keeper| keeper.prepare(consumer, end)).await
    }

    async fn commit(
        &self,
        stream: Stream,
        consumer: Consumer,
        next: Offset,
    ) -> Result<(), LogError> {
        let log = self.stream(stream)?;
        log.ask(move |keeper| keeper.commit(consumer, next)).await
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, LogError> + Send + 'static,
) -> Result<T, LogError> {
    let result = tokio::task::spawn_blocking(work).await;
    result.map_err(io::Error::other)?
}

/// Creates the directory durably, with its parents.
fn create_root(fs: &dyn Fs, dir: &Path) -> io::Result<()> {
    let mut missing = Vec::new();
    for dir in dir.ancestors() {
        if fs.list(dir)?.is_some() {
            break;
        }
        missing.push(dir);
    }
    for dir in missing.into_iter().rev() {
        match fs.create_dir(dir) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            result => result?,
        }
        if let Some(parent) = dir.parent() {
            fs.open_dir(parent)?.sync()?;
        }
    }
    let was_open = fs
        .list(dir)?
        .is_some_and(|names| names.iter().any(|name| name == STREAMS));
    if let Some((parent, name)) = dir.parent().zip(dir.file_name()).filter(|_| !was_open) {
        // An attempt before this may have made it and failed to sync its name.
        let name = name.to_string_lossy();
        let names = fs.list(parent)?.unwrap_or_default();
        let names = names.into_iter().filter(|other| *other == name).collect();
        let parent = fs.open_dir(parent)?;
        match recovery::renew_names(&*parent, names, |_| true) {
            // Then it was made by somebody else, or is where another disk begins.
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::PermissionDenied
                        | ErrorKind::ResourceBusy
                        | ErrorKind::ReadOnlyFilesystem
                        | ErrorKind::CrossesDevices
                ) => {}
            result => {
                result?;
                parent.sync()?;
            }
        }
    }
    Ok(())
}

const STREAMS: &str = "streams";
const ID: &str = "id";
const COPY_OF: &str = "copy-of";
/// First line of the streams file.
const FORMAT: &str = "disk-log-1";

/// Creates new streams, and fails if one that existed is gone. It would otherwise
/// start again at offset 0 with its consumers forgotten.
fn open_streams_file(fs: &dyn Fs, root: &Path, config: &Config) -> io::Result<()> {
    let mut known = read_streams(read_line(&*fs.open_dir(root)?, STREAMS)?, root)?;
    let before = known.len();
    for (stream, _) in &config.streams {
        let name = stream.name();
        let listed = known.iter().any(|known| known == name);
        if fs.list(&root.join(name))?.is_none() {
            if listed {
                let message = format!("the directory of log stream {name} in {root:?} is gone");
                return Err(io::Error::new(ErrorKind::NotFound, message));
            }
            recovery::create_stream(fs, root, name)?;
        }
        if !listed {
            known.push(name.to_owned());
        }
    }
    if known.len() > before {
        write_line(fs, root, STREAMS, &known.join(" "))?;
    }
    Ok(())
}

/// The words of the streams file, after a check of the version.
fn read_streams(line: Option<String>, root: &Path) -> io::Result<Vec<String>> {
    let line = line.unwrap_or_else(|| FORMAT.to_owned());
    let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
    if words[0] != FORMAT {
        let message = format!("the log in {root:?} has the unknown format {}", words[0]);
        return Err(io::Error::new(ErrorKind::InvalidData, message));
    }
    Ok(words)
}

fn open_id(fs: &dyn Fs, root: &Path) -> io::Result<String> {
    if let Some(id) = read_line(&*fs.open_dir(root)?, ID)? {
        return Ok(id);
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    write_line(fs, root, ID, &id)?;
    Ok(id)
}

/// Reads a file written by [`write_line`].
fn read_line(dir: &dyn Dir, name: &str) -> io::Result<Option<String>> {
    match dir.open(name) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        file => parse_line(&*file?, Path::new(name)).map(Some),
    }
}

fn parse_line(file: &dyn File, path: &Path) -> io::Result<String> {
    let mut bytes = vec![0; usize::try_from(file.len()?.min(4096)).unwrap_or(4096)];
    read_full(file, &mut bytes, 0)?;
    let text = String::from_utf8(bytes).ok();
    let line = text.as_deref().and_then(|text| {
        let (crc, line) = text.strip_suffix('\n')?.split_once(' ')?;
        (crc == checksum(line)).then(|| line.to_owned())
    });
    let damaged = || {
        let message = format!("{path:?} is damaged");
        io::Error::new(ErrorKind::InvalidData, message)
    };
    line.ok_or_else(damaged)
}

/// Replaces a file durably, at once.
fn write_line(fs: &dyn Fs, root: &Path, name: &str, line: &str) -> io::Result<()> {
    let dir = fs.open_dir(root)?;
    let temporary = format!("{name}.new");
    match dir.remove(&temporary) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let file = dir.create(&temporary)?;
    write_all(&*file, format!("{} {line}\n", checksum(line)).as_bytes(), 0)?;
    file.sync()?;
    dir.rename(&temporary, name)?;
    dir.sync()
}

fn checksum(line: &str) -> String {
    format!("{:08x}", crc32c::crc32c(line.as_bytes()))
}
