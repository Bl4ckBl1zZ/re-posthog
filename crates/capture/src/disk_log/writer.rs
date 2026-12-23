//! The thread that writes the records of one stream. Appends that arrive while it
//! waits for the disk are written together, with one sync.

use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use app_core::log::{LogError, Offset};
use bytes::Bytes;
use tokio::sync::oneshot;

use super::fs::{File, is_out_of_space, write_all};
use super::positions::{End, EndFile};
use super::record::{HEADER, Header};
use super::stream::{Segment, Shared, now_ms, segment_name};

/// A group commit takes no more appends after this.
const GROUP_BYTES: u64 = 8 * 1024 * 1024;
const BUFFER: usize = 256 * 1024;
/// The end file is synced after this time without appends.
const IDLE: Duration = Duration::from_secs(1);
/// Without appends, the running time is stored this often.
const TICK: Duration = Duration::from_secs(10 * 60);

pub(super) struct Append {
    pub records: Vec<Bytes>,
    /// With headers.
    pub bytes: u64,
    pub reply: oneshot::Sender<Result<Offset, LogError>>,
    pub shared: Arc<Shared>,
}

impl Drop for Append {
    fn drop(&mut self) {
        let queued = &self.shared.counters.queued_bytes;
        queued.fetch_sub(self.bytes, Relaxed);
    }
}

pub(super) struct Writer {
    pub shared: Arc<Shared>,
    pub segment_bytes: u64,
    pub segment_age: Duration,
    pub end_file: EndFile,
    pub active: Option<Active>,
    pub buffer: Vec<u8>,
}

pub(super) struct Active {
    file: Box<dyn File>,
    marker: u64,
    len: u64,
    since: Instant,
}

/// Why nothing of a group was stored, as far as the callers may know.
enum Failed {
    Full,
    Io(io::Error),
    ForGood,
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.shared
            .failure
            .set_if_panicking("the writer has crashed");
    }
}

impl Writer {
    pub fn run(mut self, appends: &Receiver<Append>) {
        let mut end_synced = true;
        loop {
            let wait = if end_synced { TICK } else { IDLE };
            match appends.recv_timeout(wait) {
                Ok(first) => {
                    let mut bytes = first.bytes;
                    let mut group = vec![first];
                    while bytes < GROUP_BYTES
                        && let Ok(next) = appends.try_recv()
                    {
                        bytes += next.bytes;
                        group.push(next);
                    }
                    self.commit(group);
                    self.shared.watch_level();
                    end_synced = false;
                }
                Err(stop) => {
                    self.store_end();
                    end_synced = true;
                    if stop == RecvTimeoutError::Disconnected {
                        return;
                    }
                }
            }
        }
    }

    /// Also stores the running time, which goes on without appends.
    fn store_end(&mut self) {
        let end = End {
            offset: self.shared.state().end,
            running: self.shared.running.ms(),
        };
        let stored = self.end_file.write(end);
        if let Err(error) = stored.and_then(|()| self.end_file.sync()) {
            let what = "sync of the end file failed";
            self.shared.failure.set(what, &error);
        }
    }

    fn refuse(append: Append, failed: &Failed, shared: &Shared) {
        let error = match failed {
            Failed::Full => {
                shared.counters.rejected_appends.fetch_add(1, Relaxed);
                shared.set_refused(true);
                LogError::Full
            }
            Failed::Io(error) => {
                shared.counters.failed_appends.fetch_add(1, Relaxed);
                io::Error::new(error.kind(), format!("write failed: {error}")).into()
            }
            Failed::ForGood => {
                shared.counters.failed_appends.fetch_add(1, Relaxed);
                let why = shared.failure.get().unwrap_or("a sync failed");
                LogError::Unavailable(why.to_owned())
            }
        };
        reply(append, Err(error));
    }

    fn commit(&mut self, mut group: Vec<Append>) {
        // Nobody waits for these any more, and storing them could make duplicates.
        group.retain(|append| !append.reply.is_closed());
        if self.shared.failure.get().is_some() {
            for append in group {
                Self::refuse(append, &Failed::ForGood, &self.shared);
            }
            return;
        }
        let wanted = group.iter().map(|append| append.bytes).sum();
        let mut room = self.make_room(wanted);
        let mut accepted = Vec::with_capacity(group.len());
        for append in group {
            if append.bytes <= room {
                room -= append.bytes;
                accepted.push(append);
            } else {
                Self::refuse(append, &Failed::Full, &self.shared);
            }
        }
        if accepted.is_empty() {
            return;
        }
        match self.store(&accepted) {
            Ok(mut offset) => {
                for append in accepted {
                    let first = offset;
                    offset += append.records.len() as Offset;
                    reply(append, Ok(first));
                }
            }
            Err(failed) => {
                for append in accepted {
                    Self::refuse(append, &failed, &self.shared);
                }
            }
        }
    }

    fn make_room(&mut self, wanted: u64) -> u64 {
        let room = self.shared.make_room(wanted);
        if room >= wanted || self.active.is_none() {
            return room;
        }
        let consumed = {
            let state = self.shared.state();
            state.passed().is_some_and(|passed| passed >= state.end)
        };
        if !consumed {
            return room;
        }
        // Only the current segment is left, and everybody is done with it.
        self.seal();
        self.shared.make_room(wanted)
    }

    fn seal(&mut self) {
        self.active = None;
        self.shared.state().writing = false;
    }

    /// Makes the records durable, then readable. Returns the first offset.
    fn store(&mut self, group: &[Append]) -> Result<Offset, Failed> {
        let bytes: u64 = group.iter().map(|append| append.bytes).sum();
        let count: usize = group.iter().map(|append| append.records.len()).sum();
        let count = u32::try_from(count).map_err(|_| Failed::Full)?;
        let first = self.shared.state().end;
        if self.active.as_ref().is_some_and(|active| {
            let old = active.since.elapsed() >= self.segment_age;
            active.len > 0 && (old || active.len + bytes > self.segment_bytes)
        }) {
            self.seal();
        }
        if self.active.is_none() {
            self.active = Some(self.create(first)?);
        }
        let Some(active) = &mut self.active else {
            return Err(Failed::ForGood);
        };

        let start = active.len;
        let (time, running) = (now_ms(), self.shared.running.ms());
        let group_header = Header {
            offset: first,
            time,
            running,
            index: 0,
            count,
            len: 0,
            crc: 0,
        };
        if let Err(error) = write_group(
            &*active.file,
            (active.marker, start),
            group_header,
            group,
            &mut self.buffer,
        ) {
            // Remove the part that was written, so the next group starts clean.
            if let Err(error) = active.file.set_len(start) {
                let what = "cannot undo a failed write";
                self.shared.failure.set(what, &error);
                return Err(Failed::ForGood);
            }
            if is_out_of_space(&error) {
                return Err(Failed::Full);
            }
            let what = format!("cannot write to the log: {error}");
            self.shared.counters.write_problem.set(what);
            return Err(Failed::Io(error));
        }
        let begin = Instant::now();
        let synced = active.file.sync();
        self.shared.counters.synced(begin.elapsed());
        if let Err(error) = synced {
            self.shared.failure.set("sync of a segment failed", &error);
            return Err(Failed::ForGood);
        }
        // The next process has to find the file by its name.
        let found = active.file.links().and_then(|links| {
            let found = links > 0 && self.shared.is_in_place()?;
            found.then_some(()).ok_or(io::ErrorKind::NotFound.into())
        });
        if let Err(error) = found {
            let what = "the log directory was moved or deleted";
            self.shared.failure.set(what, &error);
            return Err(Failed::ForGood);
        }
        let end = first + u64::from(count);
        // If the disk goes away during a sync, the kernel can say that the sync worked,
        // although nothing was stored. Every later write fails then. So nothing is
        // acknowledged before a write after the sync has worked too.
        let written = self.end_file.write(End {
            offset: end,
            running,
        });
        if let Err(error) = written {
            let what = "write of the end file failed";
            self.shared.failure.set(what, &error);
        }
        // Another stream, on the same disk, may have been the first to notice.
        if self.shared.failure.get().is_some() {
            return Err(Failed::ForGood);
        }
        active.len += bytes;

        {
            let mut state = self.shared.state();
            state.end = end;
            if let Some(segment) = state.segments.back_mut() {
                segment.len = active.len;
                segment.end = end;
                segment.first_time.get_or_insert(time);
                segment.last_running = running;
                segment.hint(first, start, time);
            }
        }
        let counters = &self.shared.counters;
        counters.appended_records.fetch_add(count.into(), Relaxed);
        counters.appended_bytes.fetch_add(bytes, Relaxed);
        counters.write_problem.clear();
        self.shared.set_refused(false);
        self.shared.end.send_replace(end);
        Ok(first)
    }

    fn create(&self, base: Offset) -> Result<Active, Failed> {
        let marker = rand::random::<u64>();
        let file = match self.shared.dir.create(&segment_name(base, marker)) {
            Ok(file) => file,
            Err(error) if is_out_of_space(&error) => return Err(Failed::Full),
            Err(error) => {
                let what = format!("cannot create a log segment: {error}");
                self.shared.counters.write_problem.set(what);
                return Err(Failed::Io(error));
            }
        };
        // Without this the whole file could be gone after a power loss.
        self.shared.sync_dir().map_err(|_| Failed::ForGood)?;
        let mut state = self.shared.state();
        state.writing = true;
        state.segments.push_back(Segment {
            base,
            end: base,
            marker,
            len: 0,
            first_time: None,
            last_running: self.shared.running.ms(),
            hints: Vec::new(),
        });
        Ok(Active {
            file,
            marker,
            len: 0,
            since: Instant::now(),
        })
    }
}

fn reply(append: Append, result: Result<Offset, LogError>) {
    let (reply, _) = oneshot::channel();
    let mut append = append;
    let sender = std::mem::replace(&mut append.reply, reply);
    // Free the records and the queue space first.
    drop(append);
    let _ = sender.send(result);
}

fn write_group(
    file: &dyn File,
    (marker, mut pos): (u64, u64),
    group_header: Header,
    group: &[Append],
    buffer: &mut Vec<u8>,
) -> io::Result<()> {
    buffer.clear();
    let records = group.iter().flat_map(|append| &append.records);
    for (index, payload) in (0..group_header.count).zip(records) {
        let header = Header {
            offset: group_header.offset + u64::from(index),
            index,
            len: u32::try_from(payload.len()).map_err(io::Error::other)?,
            crc: crc32c::crc32c(payload),
            ..group_header
        };
        if buffer.len() + HEADER + payload.len() > BUFFER {
            write_all(file, buffer, pos)?;
            pos += buffer.len() as u64;
            buffer.clear();
        }
        buffer.extend_from_slice(&header.encode(marker));
        if payload.len() <= BUFFER - HEADER {
            buffer.extend_from_slice(payload);
        } else {
            write_all(file, buffer, pos)?;
            pos += buffer.len() as u64;
            buffer.clear();
            write_all(file, payload, pos)?;
            pos += payload.len() as u64;
        }
    }
    write_all(file, buffer, pos)
}
