//! Opening a stream: finds the end, cuts what was never acknowledged, and makes
//! everything that stays durable again.

use std::collections::VecDeque;
use std::io::{self, ErrorKind};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

use app_core::log::{Offset, Stream};
use tokio::sync::watch;

use super::fs::{
    Dir, File, Fs, is_out_of_space, read_full, read_or_zero, until_next_block, write_all,
};
use super::metrics::Counters;
use super::patience::Patience;
use super::positions::{End, EndFile, PositionsFile, Stored};
use super::record::{Found, HEADER, Header, Scanner, UNKNOWN};
use super::stream::{Failure, Running, Segment, Shared, State, parse_segment_name, segment_name};
use super::{Config, Limits};

pub(super) const POSITIONS: &str = "positions";
const END: &str = "end";

pub(super) struct Opened {
    pub shared: Arc<Shared>,
    pub positions: PositionsFile,
    pub stored: Stored,
    pub end_file: EndFile,
    /// First offset that is in a segment.
    pub kept: Offset,
}

/// Creates the directory of a new stream. It appears at once and complete, so one
/// without positions is always a damaged one.
pub(super) fn create_stream(fs: &dyn Fs, root: &Path, name: &str) -> io::Result<()> {
    let temporary = format!("{name}.new");
    let path = root.join(&temporary);
    let old = fs.list(&path)?;
    if old.is_none() {
        fs.create_dir(&path)?;
    }
    let dir = fs.open_dir(&path)?;
    for name in old.unwrap_or_default() {
        dir.remove(&name)?;
    }
    PositionsFile::init(&*dir.create(POSITIONS)?)?;
    let end = End {
        offset: 0,
        running: 0,
    };
    EndFile::init(dir.create(END)?, end)?;
    dir.sync()?;
    let root = fs.open_dir(root)?;
    root.rename(&temporary, name)?;
    root.sync()
}

/// Ending of a name while [`renew_names`] works on it.
const AGAIN: &str = ".again";

/// After a failed sync of a directory, the kernel goes on showing names that are not on
/// the disk, and does not try to write them again: the next sync works, but proves
/// nothing. A process that starts then cannot tell. So this changes the names that
/// `matters` and puts them back. After the next sync, which the caller does, they are
/// on the disk.
///
/// A crash can leave the other name. The next call puts it back first.
pub(super) fn renew_names(
    dir: &dyn Dir,
    names: Vec<String>,
    matters: impl Fn(&str) -> bool,
) -> io::Result<()> {
    let (left, mut names): (Vec<_>, Vec<_>) =
        names.into_iter().partition(|name| name.ends_with(AGAIN));
    for other in left {
        let name = other.trim_end_matches(AGAIN).to_owned();
        if names.contains(&name) {
            let message = format!("both {name} and {other} exist in the log directory");
            return Err(io::Error::new(ErrorKind::AlreadyExists, message));
        }
        dir.rename(&other, &name)?;
        names.push(name);
    }
    for name in names.iter().filter(|name| matters(name)) {
        let other = format!("{name}{AGAIN}");
        match dir.rename(name, &other) {
            // A full disk must not keep the log closed, and is no sign of a failed sync.
            Err(error) if is_out_of_space(&error) => {
                tracing::warn!(%error, "cannot renew the names of the log files");
                return Ok(());
            }
            result => result?,
        }
        dir.rename(&other, name)?;
    }
    Ok(())
}

/// Opens a file that will be written. If a copy of the log shares it through a hard
/// link, it first gets its own, so that one log never writes into another.
fn open_own(dir: &dyn Dir, name: &str) -> io::Result<Box<dyn File>> {
    let shared = dir.open(name)?;
    if shared.links()? <= 1 {
        return Ok(shared);
    }
    let copy = || -> io::Result<()> {
        let temporary = format!("{name}{TEMPORARY}");
        let own = dir.create(&temporary)?;
        let len = shared.len()?;
        let mut buffer = vec![0; COPY_CHUNK];
        let mut pos = 0;
        while pos < len {
            let left = usize::try_from(len - pos).unwrap_or(usize::MAX);
            let chunk = &mut buffer[..left.min(COPY_CHUNK)];
            read_full(&*shared, chunk, pos)?;
            write_all(&*own, chunk, pos)?;
            pos += chunk.len() as u64;
        }
        own.sync()?;
        dir.rename(&temporary, name)?;
        dir.sync()
    };
    copy().map_err(|error| {
        let message = format!(
            "the log file {name} has another hard link, so it must be copied before \
             this log can write to it, but that failed: {error}"
        );
        io::Error::new(error.kind(), message)
    })?;
    dir.open(name)
}

/// Ending of files that are not finished.
const TEMPORARY: &str = ".new";
const COPY_CHUNK: usize = 256 * 1024;

struct SegmentFile {
    base: Offset,
    marker: u64,
    len: u64,
}

impl SegmentFile {
    fn name(&self) -> String {
        segment_name(self.base, self.marker)
    }
}

pub(super) fn open_stream(
    fs: &dyn Fs,
    root: &Path,
    stream: Stream,
    config: &Config,
    limits: Limits,
    failure: Arc<Failure>,
) -> io::Result<Opened> {
    let path = root.join(stream.name());
    let dir = fs.open_dir(&path)?;
    let is_ours =
        |name: &str| name == POSITIONS || name == END || parse_segment_name(name).is_some();
    renew_names(&*dir, fs.list(&path)?.unwrap_or_default(), is_ours)?;
    dir.sync()?;
    let mut files = Vec::new();
    for name in fs.list(&path)?.unwrap_or_default() {
        if let Some((base, marker)) = parse_segment_name(&name) {
            let len = dir.open(&name)?.len()?;
            files.push(SegmentFile { base, marker, len });
        } else if name.ends_with(TEMPORARY) {
            dir.remove(&name)?;
        } else if name != POSITIONS && name != END {
            tracing::warn!(?path, name, "unknown file in the log directory");
        }
    }
    files.sort_by_key(|file| (file.base, file.len));

    let positions = open_own(&*dir, POSITIONS).map_err(|error| {
        let message = format!("cannot open the consumer positions of {path:?}: {error}");
        io::Error::new(error.kind(), message)
    })?;
    let (mut positions, mut stored) = PositionsFile::open(positions)?;
    let (end_file, slots) = match open_own(&*dir, END) {
        Ok(file) => {
            let (file, slots) = EndFile::open(file)?;
            (Some(file), slots)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => (None, [None; 2]),
        Err(error) => return Err(error),
    };
    let known = Known::new(&stored, slots);

    let mut tail = Tail {
        next: known.offset,
        ..Tail::default()
    };
    if let Some(last) = files.last_mut() {
        let file = open_own(&*dir, &last.name())?;
        tail = recover_tail(&*file, last, &known)?;
    }
    let next = tail.next;

    // All that is left was deleted before, but the sync after that failed.
    while let Some(oldest) = files.first()
        && oldest.base < stored.deleted
    {
        // It is not needed, so opening goes on.
        if let Err(error) = dir.remove(&oldest.name()) {
            tracing::warn!(?path, %error, "cannot delete an old log segment");
        }
        files.remove(0);
    }

    let mut first_headers = Vec::with_capacity(files.len());
    for file in &files {
        first_headers.push(first_header(&*dir, file)?);
    }
    let stored_running = slots.iter().flatten().map(|end| end.running);
    let written = first_headers.iter().flatten().map(|h| h.running);
    let running = stored_running.chain(written).chain([tail.running]);
    let running = Running::new(running.max().unwrap_or(0));

    let end = End {
        offset: next,
        running: running.ms(),
    };
    let end_file = match end_file {
        Some(mut file) => {
            file.write(end)?;
            file.sync()?;
            file
        }
        None => {
            let file = EndFile::init(dir.create(END)?, end)?;
            dir.sync()?;
            file
        }
    };
    // Left over from a crash before the first write. The end is durable now, so
    // the name of the file is no longer needed for it.
    while let Some(last) = files.pop_if(|file| file.len == 0 && file.base == next) {
        dir.remove(&last.name())?;
        dir.sync()?;
    }

    let mut segments = VecDeque::with_capacity(files.len());
    // Newest first, since a segment ends where the next one begins.
    let (mut end, mut last_running) = (next, running.ms());
    for (file, header) in files.iter().zip(&first_headers).rev() {
        segments.push_front(Segment {
            base: file.base,
            end,
            marker: file.marker,
            len: file.len,
            first_time: header.map(|header| header.time),
            last_running,
            hints: Vec::new(),
        });
        end = file.base;
        last_running = header.map_or(last_running, |header| header.running);
    }
    let kept = segments.front().map_or(next, |segment| segment.base);
    let consumers = stored.consumers.values();
    let waiting = consumers.map(|s| s.position.committed).min();
    let first = kept.min(waiting.unwrap_or(kept));
    // What the last process deleted. If somebody still needs records before `kept`,
    // files are missing, and must stay if they come back.
    if waiting.is_some_and(|waiting| stored.deleted < kept && kept <= waiting) {
        stored.deleted = kept;
        positions.save(&stored)?;
    }
    let bounds = (first, next, stored.deleted);
    let shared = Arc::new(Shared {
        stream,
        path,
        dir,
        limits,
        patience: Patience::new(config.read_patience),
        running,
        state: Mutex::new(State::new(bounds, segments, stored.consumers.clone())),
        end: watch::Sender::new(next),
        failure,
        counters: Counters::default(),
        deleting: Mutex::default(),
        syncing_dir: Mutex::default(),
    });
    if tail.torn > 0 {
        shared.counters.torn_bytes.fetch_add(tail.torn, Relaxed);
        let (stream, torn) = (stream.name(), tail.torn);
        tracing::warn!(stream, torn, "cut off unacknowledged bytes after a crash");
    }
    let mut lost = tail.lost;
    if first < kept {
        lost.push(first..kept);
    }
    for range in lost {
        shared.report_lost(range, "found when the log was opened");
    }
    Ok(Opened {
        shared,
        positions,
        stored,
        end_file,
        kept,
    })
}

fn first_header(dir: &dyn Dir, file: &SegmentFile) -> io::Result<Option<Header>> {
    let mut bytes = [0; HEADER];
    read_or_zero(&*dir.open(&file.name())?, &mut bytes, 0)?;
    Ok(Header::decode(file.marker, &bytes))
}

/// What the small files say about the end of the stream.
struct Known {
    /// All offsets before this are in use.
    offset: Offset,
    /// There can be more, since a newer entry was damaged.
    maybe_more: bool,
}

impl Known {
    fn new(stored: &Stored, slots: [Option<End>; 2]) -> Self {
        let slot = slots.iter().flatten().map(|end| end.offset).max();
        let positions = stored.consumers.values().map(|saved| saved.position);
        let used = positions.map(|p| p.committed.max(p.prepared.unwrap_or(0)));
        let used = used.max().unwrap_or(0);
        Self {
            offset: used.max(stored.end).max(slot.unwrap_or(0)),
            maybe_more: slots.contains(&None),
        }
    }
}

#[derive(Default)]
struct Tail {
    next: Offset,
    /// Of the last record.
    running: u64,
    torn: u64,
    lost: Vec<Range<Offset>>,
}

/// Brings the last segment in order. All others were durable before it was made.
fn recover_tail(file: &dyn File, segment: &mut SegmentFile, known: &Known) -> io::Result<Tail> {
    let scan = || {
        let start = (segment.base, 0);
        Scanner::new(file, segment.marker, start, UNKNOWN, segment.len)
    };

    // First pass: the last group commit, and where the intact records end.
    let mut scanner = scan();
    let mut last: Option<Header> = None;
    let mut last_pos = 0;
    let (mut end, mut end_pos) = (segment.base, 0);
    let mut damaged = false;
    loop {
        match scanner.find()? {
            Found::End => break,
            Found::Lost(..) => damaged = true,
            Found::Header(header) => {
                if last.is_none_or(|last| last.group() != header.group()) {
                    last_pos = scanner.pos;
                }
                last = Some(header);
                let intact = scanner.check(&header)?;
                damaged |= !intact;
                (end, end_pos) = (scanner.next, scanner.pos);
            }
        }
    }

    // Everything before `durable` was acknowledged, or could have been. The whole
    // last group counts if its end could have been stored but cannot be read.
    let mut durable = known.offset.max(segment.base);
    // The disk can fail to read something that is still there. Then nothing is cut,
    // and it can be read later.
    let unreadable = scanner.unreadable;
    let maybe_more = known.maybe_more || unreadable;
    if let Some(group) = last.map(|header| header.group()) {
        durable = durable.max(if maybe_more { group.end } else { group.start });
    }
    if maybe_more && damaged {
        // Nothing tells whether the damaged tail was acknowledged, so assume the
        // largest number of records that it can have.
        durable = durable.max(end + (segment.len - end_pos).div_ceil(HEADER as u64));
    }
    if unreadable {
        tracing::error!(
            segment = segment.name(),
            "cannot read all of the last segment"
        );
    }

    // Second pass: cut at the first damage that was never acknowledged.
    let mut lost = Vec::new();
    let mut cut = None;
    if damaged && !unreadable {
        let mut scanner = scan();
        loop {
            let (offset, pos) = (scanner.next, scanner.pos);
            let range = match scanner.find()? {
                Found::End => break,
                Found::Lost(range, _) => range,
                Found::Header(header) if !scanner.check(&header)? => offset..offset + 1,
                Found::Header(_) => continue,
            };
            if offset >= durable && !scanner.unreadable {
                cut = Some((offset, pos));
                break;
            }
            // A damaged tail has no end. What it lost is counted below.
            if range.end != UNKNOWN {
                lost.push(range);
            }
        }
    }
    let mut torn = 0;
    if let Some((offset, pos)) = cut {
        torn = segment.len - pos;
        file.set_len(pos)?;
        (segment.len, end, end_pos) = (pos, offset, pos);
    }
    // The last process may have stopped before its last sync, or after a failed
    // one. Then the kernel shows data that is not on disk and will never be
    // written, unless it is written again.
    rewrite(file, last_pos.min(end_pos), end_pos)?;
    file.sync()?;
    let next = end.max(durable);
    if end < next {
        lost.push(end..next);
    }
    Ok(Tail {
        next,
        running: last.map_or(0, |header| header.running),
        torn,
        lost,
    })
}

fn rewrite(file: &dyn File, mut from: u64, to: u64) -> io::Result<()> {
    let mut buffer = vec![0; 256 * 1024];
    let mut careful = false;
    while from < to {
        let left = usize::try_from(to - from).unwrap_or(usize::MAX);
        let size = if careful {
            until_next_block(from)
        } else {
            buffer.len()
        };
        let chunk = &mut buffer[..left.min(size)];
        match read_full(file, chunk, from) {
            Ok(()) => write_all(file, chunk, from)?,
            // Bad sectors: go around them, and leave them for a second try.
            Err(_) if !careful => {
                careful = true;
                continue;
            }
            Err(error) => tracing::warn!(from, %error, "cannot read a part of the log"),
        }
        from += chunk.len() as u64;
    }
    Ok(())
}
