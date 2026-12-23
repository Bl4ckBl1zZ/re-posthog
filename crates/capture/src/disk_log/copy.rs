//! Restoring a backup while this log goes on: ingestion returns to where it was
//! when the copy was made, and processes everything since then again.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use app_core::log::{Consumer, LogError, Position, Stream};

use super::fs::{Disk, Fs};
use super::positions::{PositionsFile, Saved};
use super::recovery::{POSITIONS, open_stream};
use super::stream::Failure;
use super::{COPY_OF, Config, ID, Limits, STREAMS, blocking, parse_line, read_streams};

/// All streams that this version knows.
pub(super) const KNOWN: [Stream; 3] = [Stream::Events, Stream::Replay, Stream::Logs];

/// The id of a log, also while it is in use, or for a copy the id of the log that it
/// was made from. `None` if there is neither `id` nor `copy-of`.
pub fn read_id(log: &Path) -> io::Result<Option<String>> {
    match read_only(&log.join(ID))? {
        None => read_only(&log.join(COPY_OF)),
        id => Ok(id),
    }
}

/// Whose log it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// `None` if it was not opened since it was made, or since it was copied.
    pub id: Option<String>,
    /// The log that it is a copy of.
    pub copy_of: Option<String>,
}

/// `None` if there is no log. It can be in use.
pub fn find(log: &Path) -> io::Result<Option<Found>> {
    if read_only(&log.join(STREAMS))?.is_none() {
        return Ok(None);
    }
    Ok(Some(Found {
        id: read_only(&log.join(ID))?,
        copy_of: read_only(&log.join(COPY_OF))?,
    }))
}

/// Does not need write access.
fn read_only(path: &Path) -> io::Result<Option<String>> {
    match std::fs::File::open(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        file => parse_line(&file?, path).map(Some),
    }
}

/// Moves the ingest consumer of every stream to its position in `copy`, which is
/// an earlier copy of the log in `log`. A batch that was prepared then is prepared
/// again, with the same token.
/// Other consumers stay where they are. Nobody may have the log open.
///
/// All positions are checked before the first one is changed, so it fails without a
/// change if the log no longer has all records since then. If it is interrupted, run
/// it again: the result is the same. It refuses a copy of another log, and also one
/// from before this log was itself replaced by a copy, since offsets after that copy
/// belong to other records now.
///
/// Returns the new positions.
pub async fn reset_to_copy(
    log: impl Into<PathBuf>,
    copy: impl Into<PathBuf>,
) -> Result<Vec<(Stream, Position)>, LogError> {
    let (log, copy) = (log.into(), copy.into());
    blocking(move || reset(&log, &copy)).await
}

fn invalid(message: String) -> LogError {
    io::Error::new(ErrorKind::InvalidInput, message).into()
}

fn streams(log: &Path) -> Result<Vec<String>, LogError> {
    let line = read_only(&log.join(STREAMS))?;
    if line.is_none() {
        return Err(invalid(format!("there is no log in {log:?}")));
    }
    Ok(read_streams(line, log)?)
}

fn reset(log: &Path, copy: &Path) -> Result<Vec<(Stream, Position)>, LogError> {
    let names = streams(log)?;
    let copied = streams(copy)?;
    let _lock = Disk.lock(&log.join("lock")).map_err(|error| {
        let message = format!("cannot lock the log in {log:?}, stop the app first: {error}");
        io::Error::new(error.kind(), message)
    })?;
    let (id, copied_id) = (read_id(log)?, read_id(copy)?);
    if id.is_none() || id != copied_id {
        let name = |id: Option<String>| id.unwrap_or_else(|| "without an id".into());
        let (id, copied_id) = (name(id), name(copied_id));
        let message = format!("{copy:?} is not a copy of this log: {copied_id}, not {id}");
        return Err(invalid(message));
    }
    // Nothing is written or deleted here, so the limits have no effect.
    let config = Config::new(log, 0);
    let limits = Limits {
        max_bytes: u64::MAX,
        min_free_bytes: 0,
        retention: Duration::MAX,
    };
    let name = Consumer::Ingest.name();
    let mut changes = Vec::new();
    for stream in KNOWN {
        let exists = |names: &[String]| names[1..].iter().any(|name| name == stream.name());
        if !exists(&names) {
            if exists(&copied) {
                return Err(invalid(format!("{log:?} has no stream {}", stream.name())));
            }
            continue;
        }
        let failure = Arc::new(Failure::default());
        let opened = open_stream(&Disk, log, stream, &config, limits, failure, true)?;
        let before = if exists(&copied) {
            let path = copy.join(stream.name()).join(POSITIONS);
            let stored = PositionsFile::read(&std::fs::File::open(path)?)?;
            stored.consumers.get(name).cloned()
        } else {
            None
        };
        let to = match before {
            Some(saved) => saved,
            None if !opened.stored.consumers.contains_key(name) => continue,
            // It was added after the copy, so nothing had been processed.
            None => Saved::committed(0),
        };
        let end = opened.shared.state().end;
        for requested in [Some(to.position.committed), to.position.prepared]
            .into_iter()
            .flatten()
        {
            if requested < opened.kept || requested > end {
                return Err(LogError::OutOfRange {
                    requested,
                    first: opened.kept,
                    end,
                });
            }
        }
        changes.push((stream, to, opened));
    }
    let mut done = Vec::new();
    for (stream, to, mut opened) in changes {
        let consumers = &mut opened.stored.consumers;
        let position = to.position;
        consumers.insert(name.to_owned(), to);
        opened
            .positions
            .save(&opened.stored)
            .map_err(io::Error::from)?;
        done.push((stream, position));
    }
    Ok(done)
}
