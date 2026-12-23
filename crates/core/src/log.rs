//! The durable log between capture and its consumers.
//!
//! # Rules for every implementation
//! - An offset is never used twice: not after records are deleted, not after
//!   corruption, not after a restart. The next offset is never below a commit or a
//!   prepared end. If recovery finds fewer records than that, the missing offsets
//!   are reported as [`Entry::Lost`]. If the number of lost records is unknown, it
//!   skips ahead by an upper bound.
//! - Records become readable only once they are durable. After a crash, recovery
//!   makes data durable again before anyone can read it.
//! - Records are deleted only when every registered consumer has passed them, and
//!   the commits that allow it are durable. Without any consumer, nothing is
//!   deleted. An implementation may keep records longer.
//! - Only one process has a log open at a time. `open` fails if stored positions
//!   cannot be read. It never treats those consumers as new.
//! - When the log is full, or refuses writes after a failed fsync, everything
//!   except `append` still works, so consumers can drain it. Space for positions
//!   is reserved in advance.
//! - The id is in a file of its own, which a copy of the log must not have under the
//!   same name. `open` makes a new id if there is none. A restored copy gives its
//!   next offsets to other records, so it must not use the old id for new batches.
//! - If a call that changes something fails or is dropped, the change has happened
//!   completely or not at all, and never takes effect after a later call. `append`
//!   is the exception described there. Ask `position` before going on.
//!
//! # Processing a batch exactly once
//! 1. `position`. If a batch is prepared, a crash interrupted it: process exactly
//!    that range again, reading repeatedly until `next` is the prepared end.
//!    Otherwise read and choose an end.
//! 2. `prepare` the end, also if it was prepared already. This returns the token of
//!    the batch. Do not build it from the id: the batch may be older than the id.
//! 3. Insert with the token, with one insert per table for the whole batch. The
//!    target drops a second insert with the same token, so two different inserts
//!    into one table must never share one.
//! 4. `commit` the end.
//!
//! Stop the task of a consumer before `unregister` or `reset`.

use std::ops::Range;

use async_trait::async_trait;
use bytes::Bytes;

/// An independent sequence of records. Streams never delay each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Stream {
    Events,
    Replay,
    /// OpenTelemetry logs and traces.
    Logs,
}

impl Stream {
    /// Stable name, used on disk and in tokens.
    pub fn name(self) -> &'static str {
        match self {
            Self::Events => "events",
            Self::Replay => "replay",
            Self::Logs => "logs",
        }
    }
}

/// A reader with its own durable position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Consumer {
    Ingest,
    Mirror,
    /// Webhooks and other destinations. Reads only what `Ingest` has stored.
    Destinations,
}

impl Consumer {
    /// Stable name, used on disk.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ingest => "ingest",
            Self::Mirror => "mirror",
            Self::Destinations => "destinations",
        }
    }
}

/// Index of a record in its stream.
pub type Offset = u64;

/// Largest payload of one record.
pub const MAX_RECORD_BYTES: usize = 64 * 1024 * 1024;

/// Added to the payload size of each record when a read counts `max_bytes`, so
/// that many tiny records cannot use unlimited memory.
pub const RECORD_OVERHEAD: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub offset: Offset,
    pub payload: Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Record(Record),
    /// Stored records that can no longer be read, limited to the requested range.
    /// Consumers report them and go on; they never skip them silently.
    Lost {
        offsets: Range<Offset>,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    /// In offset order, covering everything from the requested offset to `next`.
    pub entries: Vec<Entry>,
    /// Where to continue. Equal to the requested offset if there was nothing.
    pub next: Offset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// Everything before this offset is done.
    pub committed: Offset,
    /// End of the batch that was started at `committed` and is not done.
    pub prepared: Option<Offset>,
}

/// Where a new consumer begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Oldest,
    End,
    /// A kept offset, or the end.
    At(Offset),
}

#[derive(Debug, thiserror::Error)]
pub enum LogError {
    /// No room for more records. The client must retry later. Only `append`.
    #[error("log is full")]
    Full,
    /// This record can never be stored. Retrying does not help. Only `append`.
    #[error("record of {size} bytes is larger than {max}")]
    TooLarge { size: usize, max: usize },
    /// Durability can no longer be guaranteed, so writes are refused until a
    /// restart. Only `append`.
    #[error("log refuses writes: {0}")]
    Unavailable(String),
    #[error("offset {requested} is outside {first}..={end}")]
    OutOfRange {
        requested: Offset,
        first: Offset,
        end: Offset,
    },
    /// A prepare or commit that goes back, passes the end of the stream, or
    /// differs from the prepared batch.
    #[error("position {requested} does not fit {position:?} with stream end {end}")]
    InvalidPosition {
        requested: Offset,
        position: Position,
        end: Offset,
    },
    #[error("consumer is not registered")]
    NotRegistered,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[async_trait]
pub trait DurableLog: Send + Sync {
    /// Random id, kept when the log is opened again. No two logs have the same.
    fn log_id(&self) -> &str;

    /// Appends all records in order, contiguously, and returns the offset of the
    /// first, or the current end if there are none. `Ok` means that every record
    /// survives a crash.
    ///
    /// After an error, or if the future is dropped, any prefix of the records may
    /// be stored, so duplicates are possible. Dropping it never affects other
    /// callers.
    async fn append(&self, stream: Stream, records: Vec<Bytes>) -> Result<Offset, LogError>;

    /// Reads from `from` up to `until`, or to the end. Stops before exceeding
    /// `max_bytes`, but returns at least one entry if there is any. `Io` means that
    /// the storage has a problem now, and the records may still be there: wait a
    /// little and try again. Only `Entry::Lost` means that they are gone.
    async fn read(
        &self,
        stream: Stream,
        from: Offset,
        until: Option<Offset>,
        max_bytes: usize,
    ) -> Result<Batch, LogError>;

    /// Returns once a record at `offset` can be read. Never misses a wake-up,
    /// and can be dropped at any time.
    async fn wait_for(&self, stream: Stream, offset: Offset) -> Result<(), LogError>;

    /// First kept offset to the end of the stream.
    async fn bounds(&self, stream: Stream) -> Result<Range<Offset>, LogError>;

    /// Durably adds a consumer. One that is already registered keeps its position.
    async fn register(
        &self,
        stream: Stream,
        consumer: Consumer,
        start: Start,
    ) -> Result<Position, LogError>;

    /// Durably removes a consumer and gives up what it has not read.
    async fn unregister(&self, stream: Stream, consumer: Consumer) -> Result<(), LogError>;

    /// Durably moves a registered consumer in one step, also backwards, and forgets
    /// its prepared batch. For operators: after ClickHouse is restored from a
    /// backup, records that are still kept can be processed again.
    async fn reset(
        &self,
        stream: Stream,
        consumer: Consumer,
        start: Start,
    ) -> Result<Position, LogError>;

    async fn position(&self, stream: Stream, consumer: Consumer) -> Result<Position, LogError>;

    /// Durably fixes the next batch as `committed..end` and returns its
    /// deduplication token, `{id}:{stream}:{consumer}:{committed}-{end}`, with the id
    /// that the log has now. It has the consumer, so that two of them can insert
    /// into the same table. Repeating it returns the same token, also if the log was opened
    /// again or got a new id since. Another end is an error until the batch is
    /// committed.
    async fn prepare(
        &self,
        stream: Stream,
        consumer: Consumer,
        end: Offset,
    ) -> Result<String, LogError>;

    /// Durably marks everything before `next` as done. If a batch is prepared,
    /// `next` must be its end.
    async fn commit(
        &self,
        stream: Stream,
        consumer: Consumer,
        next: Offset,
    ) -> Result<(), LogError>;
}
