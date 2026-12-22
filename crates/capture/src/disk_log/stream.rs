//! What the threads and readers of one stream share: its segments, how to read
//! them, and when to delete them.

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, ErrorKind};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use app_core::log::{Batch, Entry, LogError, Offset, RECORD_OVERHEAD, Record, Stream};
use tokio::sync::watch;

use super::Limits;
use super::fs::{File, Fs};
use super::metrics::{ConsumerMetrics, Counters, Level, StreamMetrics};
use super::positions::Consumers;
use super::record::{Found, Scanner};

/// Bytes between two known places in a segment, so that a reader has to walk
/// through at most this much to find an offset.
const HINT_EVERY: u64 = 256 * 1024;
/// Where recent reads stopped, so that the next one continues right there.
const CURSORS: usize = 8;
/// Only for counting each loss once.
const MAX_LOST_RANGES: usize = 4096;
const LEVEL_EVERY: Duration = Duration::from_secs(1);

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn age(time: u64) -> Duration {
    Duration::from_millis(now_ms().saturating_sub(time))
}

/// Set once, after a failed sync. Nothing after that can be trusted to be durable,
/// also if a later sync succeeds.
#[derive(Default)]
pub(super) struct Failure(OnceLock<String>);

impl Failure {
    pub fn set(&self, what: &str, error: &io::Error) {
        let message = format!("{what}: {error}");
        tracing::error!("disk log refuses writes until a restart: {message}");
        let _ = self.0.set(message);
    }

    /// So that a bug in a thread shows up in the metrics.
    pub fn set_if_panicking(&self, what: &str) {
        if std::thread::panicking() {
            self.set(what, &io::Error::other("this is a bug"));
        }
    }

    pub fn get(&self) -> Option<&str> {
        self.0.get().map(String::as_str)
    }
}

pub(super) fn segment_name(base: Offset, marker: u64) -> String {
    format!("{base:020}-{marker:016x}.seg")
}

pub(super) fn parse_segment_name(name: &str) -> Option<(Offset, u64)> {
    let (base, marker) = name.strip_suffix(".seg")?.split_once('-')?;
    let parsed = (base.parse().ok()?, u64::from_str_radix(marker, 16).ok()?);
    (segment_name(parsed.0, parsed.1) == name).then_some(parsed)
}

pub(super) struct Segment {
    pub base: Offset,
    /// Base of the next segment, or the end of the stream.
    pub end: Offset,
    pub marker: u64,
    /// Durable bytes.
    pub len: u64,
    pub first_time: Option<u64>,
    /// Not before the time of the last record.
    pub last_time: u64,
    /// Offset, place and time of some records.
    pub hints: Vec<(Offset, u64, u64)>,
}

impl Segment {
    pub fn hint(&mut self, offset: Offset, pos: u64, time: u64) {
        let last = self.hints.last().map_or(0, |hint| hint.1);
        if pos >= last + HINT_EVERY {
            self.hints.push((offset, pos, time));
        }
    }
}

pub(super) struct State {
    pub first: Offset,
    pub end: Offset,
    pub segments: VecDeque<Segment>,
    /// The writer still adds to the last segment.
    pub writing: bool,
    /// Bytes in files that could not be deleted.
    pub stuck_bytes: u64,
    /// Durable positions.
    pub positions: Consumers,
    /// The lowest position that may be on disk, for every consumer that may be on
    /// disk. While a position is being changed, that is the lower of the two.
    pub floors: BTreeMap<String, Offset>,
    /// Segment, offset and place.
    cursors: VecDeque<(Offset, Offset, u64)>,
    lost: BTreeMap<Offset, Offset>,
    level: Level,
    level_checked: Instant,
}

impl State {
    pub fn new(first: Offset, end: Offset, segments: VecDeque<Segment>, on: Consumers) -> Self {
        let floors = on
            .iter()
            .map(|(name, s)| (name.clone(), s.position.committed));
        Self {
            first,
            end,
            segments,
            writing: false,
            stuck_bytes: 0,
            floors: floors.collect(),
            positions: on,
            cursors: VecDeque::new(),
            lost: BTreeMap::new(),
            level: Level::Ok,
            level_checked: Instant::now(),
        }
    }

    pub fn size(&self) -> u64 {
        self.stuck_bytes + self.segments.iter().map(|s| s.len).sum::<u64>()
    }

    /// Every consumer has durably passed everything before this.
    pub fn passed(&self) -> Option<Offset> {
        self.floors.values().copied().min()
    }

    fn consumed_bytes(&self) -> u64 {
        let passed = self.passed().unwrap_or(0);
        let consumed = self.segments.iter().take_while(|s| s.end <= passed);
        consumed.map(|s| s.len).sum()
    }

    /// Adds to the known lost ranges and returns how many records are new.
    fn add_lost(&mut self, range: Range<Offset>) -> u64 {
        let (mut start, mut end, mut known) = (range.start, range.end, 0);
        while let Some((&a, &b)) = self.lost.range(..=end).next_back() {
            if b < start {
                break;
            }
            known += b.min(range.end).saturating_sub(a.max(range.start));
            (start, end) = (start.min(a), end.max(b));
            self.lost.remove(&a);
        }
        self.lost.insert(start, end);
        if self.lost.len() > MAX_LOST_RANGES {
            self.lost.pop_first();
        }
        range.end - range.start - known
    }
}

pub(super) struct Shared {
    pub stream: Stream,
    pub dir: PathBuf,
    pub fs: Arc<dyn Fs>,
    /// Open all the time: each handle reports a failed write-back once, so a
    /// handle opened later could miss it.
    pub dir_handle: Box<dyn File>,
    pub limits: Limits,
    pub state: Mutex<State>,
    pub end: watch::Sender<Offset>,
    pub failure: Arc<Failure>,
    pub counters: Counters,
    /// Held while deleting, so that files go away in order.
    pub deleting: Mutex<()>,
}

/// Where a read continues.
struct Place {
    path: PathBuf,
    marker: u64,
    base: Offset,
    end: Offset,
    len: u64,
    from: (Offset, u64),
}

impl Shared {
    pub fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub fn sync_dir(&self) -> io::Result<()> {
        let result = self.dir_handle.sync();
        if let Err(error) = &result {
            self.failure.set("sync of a log directory failed", error);
        }
        result
    }

    pub fn report_lost(&self, range: Range<Offset>, reason: &str) {
        let new = self.state().add_lost(range.clone());
        if new > 0 {
            self.counters.lost_records.fetch_add(new, Relaxed);
            let stream = self.stream.name();
            tracing::error!(stream, ?range, reason, "disk log lost records");
        }
    }

    /// Blocks. Follows the rules of `DurableLog::read`.
    pub fn read(
        &self,
        from: Offset,
        until: Option<Offset>,
        max_bytes: usize,
    ) -> Result<Batch, LogError> {
        let mut batch = Batch {
            entries: Vec::new(),
            next: from,
        };
        let mut size = 0;
        loop {
            let place = {
                let state = self.state();
                let (first, end) = (state.first, state.end);
                let stop = until.unwrap_or(end).min(end);
                if batch.next < first || batch.next > end {
                    if !batch.entries.is_empty() {
                        // Deleted during this read, so nobody needs the rest.
                        return Ok(batch);
                    }
                    let requested = from;
                    return Err(LogError::OutOfRange {
                        requested,
                        first,
                        end,
                    });
                }
                if batch.next >= stop {
                    return Ok(batch);
                }
                let index = state.segments.partition_point(|s| s.end <= batch.next);
                match state.segments.get(index) {
                    Some(segment) if segment.base <= batch.next => {
                        Ok((self.place(&state, segment, batch.next), stop))
                    }
                    segment => Err(segment.map_or(end, |s| s.base).min(stop)),
                }
            };
            let done = match place {
                Ok((place, stop)) => {
                    self.read_segment(&place, stop, max_bytes, &mut size, &mut batch)?
                }
                Err(end) => {
                    let lost = batch.next..end;
                    self.push_lost(
                        lost,
                        "a segment file is missing",
                        max_bytes,
                        &mut size,
                        &mut batch,
                    )
                }
            };
            if done {
                return Ok(batch);
            }
        }
    }

    fn place(&self, state: &State, segment: &Segment, offset: Offset) -> Place {
        let cursors = state.cursors.iter().filter(|c| c.0 == segment.base);
        let known = cursors.map(|c| (c.1, c.2));
        let hints = segment.hints.iter().map(|h| (h.0, h.1));
        let near = known.chain(hints).filter(|place| place.0 <= offset).max();
        Place {
            path: self.dir.join(segment_name(segment.base, segment.marker)),
            marker: segment.marker,
            base: segment.base,
            end: segment.end,
            len: segment.len,
            from: near.unwrap_or((segment.base, 0)),
        }
    }

    /// Returns whether the read is done because the batch is large enough.
    fn read_segment(
        &self,
        place: &Place,
        stop: Offset,
        max_bytes: usize,
        size: &mut usize,
        batch: &mut Batch,
    ) -> Result<bool, LogError> {
        let file = match self.fs.open(&place.path) {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if self.state().first > batch.next {
                    return Ok(false);
                }
                let lost = batch.next..place.end.min(stop);
                return Ok(self.push_lost(
                    lost,
                    "a segment file is missing",
                    max_bytes,
                    size,
                    batch,
                ));
            }
            file => file?,
        };
        let stop = stop.min(place.end);
        let mut scanner = Scanner::new(&*file, place.marker, place.from, place.end, place.len);
        let mut hints = Vec::new();
        let mut cursor = place.from;
        let mut full = false;
        while batch.next < stop && !full {
            cursor = (scanner.next, scanner.pos);
            match scanner.find()? {
                Found::End => break,
                Found::Lost(range, reason) => {
                    let lost = range.start.max(batch.next)..range.end.min(stop);
                    if !lost.is_empty() {
                        full = self.push_lost(lost, reason, max_bytes, size, batch);
                    }
                }
                Found::Header(header) => {
                    hints.push((header.offset, scanner.pos, header.time));
                    if hints.len() > 1 && scanner.pos < hints[hints.len() - 2].1 + HINT_EVERY {
                        hints.pop();
                    }
                    if header.offset < batch.next {
                        scanner.skip(&header);
                        continue;
                    }
                    let cost = RECORD_OVERHEAD + header.len as usize;
                    if !batch.entries.is_empty() && *size + cost > max_bytes {
                        full = true;
                        break;
                    }
                    let offset = header.offset;
                    if let Some(payload) = scanner.load(&header)? {
                        *size += cost;
                        batch
                            .entries
                            .push(Entry::Record(Record { offset, payload }));
                        batch.next = offset + 1;
                    } else {
                        let reason = "the checksum of the record is wrong";
                        full = self.push_lost(offset..offset + 1, reason, max_bytes, size, batch);
                    }
                }
            }
            if scanner.next <= batch.next {
                cursor = (scanner.next, scanner.pos);
            }
        }
        let mut state = self.state();
        if let Some(segment) = state.segments.iter_mut().find(|s| s.base == place.base) {
            for (offset, pos, time) in hints {
                segment.hint(offset, pos, time);
            }
        }
        state
            .cursors
            .retain(|c| (c.0, c.1) != (place.base, place.from.0));
        state.cursors.push_back((place.base, cursor.0, cursor.1));
        if state.cursors.len() > CURSORS {
            state.cursors.pop_front();
        }
        Ok(full)
    }

    /// Returns true if it did not fit in the batch.
    fn push_lost(
        &self,
        offsets: Range<Offset>,
        reason: &str,
        max_bytes: usize,
        size: &mut usize,
        batch: &mut Batch,
    ) -> bool {
        if !batch.entries.is_empty() && *size + RECORD_OVERHEAD > max_bytes {
            return true;
        }
        *size += RECORD_OVERHEAD;
        self.report_lost(offsets.clone(), reason);
        batch.next = offsets.end;
        let reason = reason.into();
        batch.entries.push(Entry::Lost { offsets, reason });
        false
    }

    /// Deletes consumed segments after their retention.
    pub fn delete_expired(&self) {
        while self.delete_oldest(true) {}
    }

    /// Deletes the oldest segment if all consumers have durably passed it.
    /// Returns whether it is worth trying the next one.
    fn delete_oldest(&self, only_expired: bool) -> bool {
        let _deleting = lock(&self.deleting);
        // Without working syncs, files could come back in any order.
        if self.failure.get().is_some() {
            return false;
        }
        let (segment, expired) = {
            let mut state = self.state();
            let passed = state.passed().unwrap_or(0);
            let deletable = state.segments.len() - usize::from(state.writing);
            let Some(oldest) = state.segments.front() else {
                return false;
            };
            let expired = age(oldest.last_time) >= self.limits.retention;
            if deletable == 0 || oldest.end > passed || (only_expired && !expired) {
                return false;
            }
            let Some(segment) = state.segments.pop_front() else {
                return false;
            };
            state.first = state.first.max(segment.end);
            state.cursors.retain(|c| c.0 != segment.base);
            let first = state.first;
            state.lost.retain(|_, end| *end > first);
            // Counted until the file is really gone.
            state.stuck_bytes += segment.len;
            (segment, expired)
        };
        let path = self.dir.join(segment_name(segment.base, segment.marker));
        match self.fs.remove(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                tracing::warn!(?path, %error, "cannot delete a log segment before a restart");
                return true;
            }
            _ => self.state().stuck_bytes -= segment.len,
        }
        if !expired {
            self.counters.deleted_early.fetch_add(1, Relaxed);
        }
        // One at a time, so that a crash cannot leave a gap between segments.
        self.sync_dir().is_ok()
    }

    /// Bytes that can be written now, after deleting what is needed for `wanted`.
    pub fn make_room(&self, wanted: u64) -> u64 {
        loop {
            let room = self.room(self.state().size());
            if room >= wanted {
                return room;
            }
            if !self.delete_oldest(false) {
                // The keeper may have deleted some while this waited for it.
                return self.room(self.state().size());
            }
        }
    }

    fn room(&self, used: u64) -> u64 {
        let free = match self.fs.free(&self.dir) {
            Ok(free) => free.saturating_sub(self.limits.min_free_bytes),
            Err(error) => {
                tracing::warn!(%error, "cannot get the free disk space");
                u64::MAX
            }
        };
        free.min(self.limits.max_bytes.saturating_sub(used))
    }

    /// Level and room, as if everything consumed was deleted.
    fn level(&self, size: u64, consumed: u64) -> (Level, u64) {
        let max = self.limits.max_bytes;
        let by_size = max.saturating_sub(size - consumed);
        let free = self.fs.free(&self.dir).unwrap_or(u64::MAX);
        let free = free.saturating_add(consumed);
        let room = by_size.min(free.saturating_sub(self.limits.min_free_bytes));
        let level = match room {
            room if room < 64 * 1024 => Level::Full,
            room if room < max / 5 => Level::Critical,
            room if room < max / 2 => Level::Warning,
            _ => Level::Ok,
        };
        (level, room)
    }

    /// Logs when the log gets full, or has room again.
    pub fn watch_level(&self) {
        let (size, consumed) = {
            let mut state = self.state();
            if state.level_checked.elapsed() < LEVEL_EVERY {
                return;
            }
            state.level_checked = Instant::now();
            (state.size(), state.consumed_bytes())
        };
        let (level, room) = self.level(size, consumed);
        let before = std::mem::replace(&mut self.state().level, level);
        let stream = self.stream.name();
        if level > before {
            tracing::error!(stream, ?level, room, "disk log is filling up");
        } else if level < before {
            tracing::info!(stream, ?level, room, "disk log has more room");
        }
    }

    pub fn metrics(&self) -> StreamMetrics {
        let state = self.state();
        let (size_bytes, consumed_bytes) = (state.size(), state.consumed_bytes());
        let consumers = state.positions.iter().map(|(name, saved)| {
            let position = saved.position;
            let next = position.committed;
            let index = state.segments.partition_point(|s| s.end <= next);
            let time = state.segments.get(index).and_then(|segment| {
                let hints = segment.hints.partition_point(|h| h.0 <= next);
                let hint = hints.checked_sub(1).map(|n| segment.hints[n].2);
                hint.or(segment.first_time)
            });
            ConsumerMetrics {
                name: name.clone(),
                position,
                lag_records: state.end.saturating_sub(next),
                lag_age: time.filter(|_| next < state.end).map(age),
            }
        });
        let consumers = consumers.collect();
        let oldest = state.segments.iter().find_map(|s| s.first_time);
        let (first, end, segments) = (state.first, state.end, state.segments.len());
        drop(state);
        let (level, room_bytes) = self.level(size_bytes, consumed_bytes);
        let get = |counter: &AtomicU64| counter.load(Relaxed);
        StreamMetrics {
            stream: self.stream,
            level,
            first,
            end,
            segments,
            size_bytes,
            consumed_bytes,
            room_bytes,
            oldest_record_age: oldest.map(age),
            consumers,
            appended_records: get(&self.counters.appended_records),
            appended_bytes: get(&self.counters.appended_bytes),
            rejected_appends: get(&self.counters.rejected_appends),
            fsync: self.counters.fsync(),
            lost_records: get(&self.counters.lost_records),
            torn_bytes: get(&self.counters.torn_bytes),
            deleted_early: get(&self.counters.deleted_early),
            queued_bytes: get(&self.counters.queued_bytes),
        }
    }
}
