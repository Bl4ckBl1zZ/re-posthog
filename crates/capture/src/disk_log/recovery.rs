//! Opening a stream: finds the end, cuts what was never acknowledged, and makes
//! everything that stays durable again.

use std::collections::VecDeque;
use std::io::{self, ErrorKind};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

use app_core::log::{Offset, Stream};
use tokio::sync::watch;

use super::Limits;
use super::fs::{File, Fs, read_full, read_or_zero, until_next_block, write_all};
use super::metrics::Counters;
use super::positions::{EndFile, PositionsFile, Stored};
use super::record::{Found, HEADER, Header, Scanner, UNKNOWN};
use super::stream::{Failure, Segment, Shared, State, now_ms, parse_segment_name};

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
    let temporary = root.join(format!("{name}.new"));
    match fs.list(&temporary)? {
        None => fs.create_dir(&temporary)?,
        Some(names) => {
            for name in names {
                fs.remove(&temporary.join(name))?;
            }
        }
    }
    PositionsFile::init(&*fs.create(&temporary.join(POSITIONS))?)?;
    EndFile::init(fs.create(&temporary.join(END))?, 0)?;
    fs.open_dir(&temporary)?.sync()?;
    fs.rename(&temporary, &root.join(name))?;
    fs.open_dir(root)?.sync()
}

struct SegmentFile {
    base: Offset,
    marker: u64,
    len: u64,
    path: PathBuf,
}

pub(super) fn open_stream(
    fs: Arc<dyn Fs>,
    root: &Path,
    stream: Stream,
    limits: Limits,
    failure: Arc<Failure>,
) -> io::Result<Opened> {
    let dir = root.join(stream.name());
    let names = fs.list(&dir)?.unwrap_or_default();
    let positions = fs.open(&dir.join(POSITIONS)).map_err(|error| {
        let message = format!("cannot open the consumer positions of {dir:?}: {error}");
        io::Error::new(error.kind(), message)
    })?;
    let (mut positions, mut stored) = PositionsFile::open(positions)?;
    let dir_handle = fs.open_dir(&dir)?;
    let (end_file, known) = match fs.open(&dir.join(END)) {
        Ok(file) => {
            let (file, end) = EndFile::open(file)?;
            (Some(file), end)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => (None, None),
        Err(error) => return Err(error),
    };

    let mut files = Vec::new();
    for name in names {
        let Some((base, marker)) = parse_segment_name(&name) else {
            if name != POSITIONS && name != END {
                tracing::warn!(?dir, name, "unknown file in the log directory");
            }
            continue;
        };
        let path = dir.join(name);
        let len = fs.open(&path)?.len()?;
        files.push(SegmentFile {
            base,
            marker,
            len,
            path,
        });
    }
    files.sort_by_key(|file| (file.base, file.len));

    // The highest offset that is known to be in use, whatever the segments say.
    let consumers = stored.consumers.values();
    let used = consumers.map(|saved| {
        let position = saved.position;
        position.committed.max(position.prepared.unwrap_or(0))
    });
    let used = used.max().unwrap_or(0).max(stored.end);
    let mut torn = 0;
    let mut lost = Vec::new();
    let next = match files.last_mut() {
        None => used.max(known.unwrap_or(0)),
        Some(last) => {
            let file = fs.open(&last.path)?;
            let tail = recover_tail(&*file, last, known, used)?;
            torn = tail.torn;
            lost = tail.lost;
            tail.next
        }
    };
    dir_handle.sync()?;
    let end_file = match end_file {
        Some(mut file) => {
            // One at a time, so that one of them is always intact.
            for _ in 0..2 {
                file.write(next)?;
                file.sync()?;
            }
            file
        }
        None => {
            let file = EndFile::init(fs.create(&dir.join(END))?, next)?;
            dir_handle.sync()?;
            file
        }
    };
    // Left over from a crash before the first write. The end is durable now, so
    // the name of the file is no longer needed for it.
    while let Some(last) = files.pop_if(|file| file.len == 0 && file.base == next) {
        fs.remove(&last.path)?;
        dir_handle.sync()?;
    }

    // Deleted before, but the sync after that failed. `first` is always the start
    // of a segment, so one that begins earlier was deleted as a whole.
    while let Some(oldest) = files.first()
        && oldest.base < stored.first
    {
        fs.remove(&oldest.path)?;
        dir_handle.sync()?;
        files.remove(0);
    }

    let mut segments = VecDeque::with_capacity(files.len());
    // Newest first, since a segment ends where the next one begins.
    let (mut end, mut last_time) = (next, now_ms());
    for file in files.iter().rev() {
        let first_time = first_header(&*fs, file)?.map(|header| header.time);
        segments.push_front(Segment {
            base: file.base,
            end,
            marker: file.marker,
            len: file.len,
            first_time,
            last_time,
            hints: Vec::new(),
        });
        end = file.base;
        last_time = first_time.unwrap_or(last_time);
    }
    let kept = segments.front().map_or(next, |segment| segment.base);
    let waiting = stored
        .consumers
        .values()
        .map(|s| s.position.committed)
        .min();
    let first = kept.min(waiting.unwrap_or(kept));
    if first > stored.first {
        stored.first = first;
        positions.save(&stored)?;
    }
    let shared = Arc::new(Shared {
        stream,
        dir,
        fs,
        dir_handle,
        limits,
        state: Mutex::new(State::new(first, next, segments, stored.consumers.clone())),
        end: watch::Sender::new(next),
        failure,
        counters: Counters::default(),
        deleting: Mutex::default(),
    });
    if torn > 0 {
        shared.counters.torn_bytes.fetch_add(torn, Relaxed);
        let stream = stream.name();
        tracing::warn!(stream, torn, "cut off unacknowledged bytes after a crash");
    }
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

fn first_header(fs: &dyn Fs, file: &SegmentFile) -> io::Result<Option<Header>> {
    let handle = fs.open(&file.path)?;
    // Only the first header, so do not read a whole chunk for it.
    let len = file.len.min(HEADER as u64);
    let mut bytes = [0; HEADER];
    read_or_zero(&*handle, &mut bytes, 0)?;
    Ok((len == HEADER as u64)
        .then(|| Header::decode(file.marker, &bytes))
        .flatten())
}

struct Tail {
    next: Offset,
    torn: u64,
    lost: Vec<Range<Offset>>,
}

/// Brings the last segment in order. All others were durable before it was made.
fn recover_tail(
    file: &dyn File,
    segment: &mut SegmentFile,
    known: Option<Offset>,
    used: Offset,
) -> io::Result<Tail> {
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

    // Everything before `durable` was acknowledged, or could have been.
    let mut durable = used.max(known.unwrap_or(0)).max(segment.base);
    if let Some(group) = last.map(|header| header.group()) {
        durable = durable.max(group.start);
        // Somebody saw a record of the last group, so all of it was durable. After
        // a recovery that kept only a part of it, `known` is inside the group.
        let seen = match known {
            Some(known) => known <= group.start && used > group.start,
            None => damaged,
        };
        if seen {
            durable = durable.max(group.end);
        }
    }
    if known.is_none() && damaged {
        // Nothing tells whether the damaged tail was acknowledged, so assume the
        // largest number of records that it can have.
        durable = durable.max(end + (segment.len - end_pos).div_ceil(HEADER as u64));
    }

    // Second pass: cut at the first damage that was never acknowledged.
    let mut lost = Vec::new();
    let mut cut = None;
    if damaged {
        let mut scanner = scan();
        loop {
            let (offset, pos) = (scanner.next, scanner.pos);
            let range = match scanner.find()? {
                Found::End => break,
                Found::Lost(range, _) => range,
                Found::Header(header) if !scanner.check(&header)? => offset..offset + 1,
                Found::Header(_) => continue,
            };
            if offset >= durable {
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
    Ok(Tail { next, torn, lost })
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
