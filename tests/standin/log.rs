//! Append-only log with one fsync for all requests that wait at the same time.
//!
//! A frame is length, checksum, payload. An offset is a byte position over all
//! segments. The position of the reader is written in place into a file that has
//! its full size from the start, so a full disk cannot block it.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::sync::{oneshot, watch};

const SEGMENT: u64 = 32 << 20;
const HEAD: usize = 8;
const SLOT: usize = 24;

pub struct Full;

struct Append {
    frames: Vec<u8>,
    done: Option<oneshot::Sender<Result<(), Full>>>,
}

pub struct Log {
    dir: PathBuf,
    queue: mpsc::SyncSender<Append>,
    end: watch::Receiver<u64>,
    committed: Arc<AtomicU64>,
    position: Mutex<(File, u64)>,
    limit: u64,
    ack_before_store: bool,
}

struct Writer {
    dir: PathBuf,
    file: File,
    /// Offset of the segment's first byte, and its length.
    base: u64,
    length: u64,
    fsync: bool,
}

pub fn frame(out: &mut Vec<u8>, payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32c::crc32c(payload).to_le_bytes());
    out.extend_from_slice(payload);
}

fn segment(dir: &Path, base: u64) -> PathBuf {
    dir.join(format!("{base:020}.log"))
}

fn create(dir: &Path, base: u64) -> std::io::Result<u64> {
    File::create(segment(dir, base))?.sync_all()?;
    Ok(base)
}

fn segments(dir: &Path) -> Result<Vec<u64>> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        let base = name
            .to_str()
            .and_then(|name| name.strip_suffix(".log")?.parse::<u64>().ok());
        all.extend(base);
    }
    all.sort_unstable();
    Ok(all)
}

fn sync_dir(dir: &Path) -> std::io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Length of the valid frames at the start.
fn valid(data: &[u8]) -> usize {
    let mut at = 0;
    while let Some((_, next)) = parse(data, at) {
        at = next;
    }
    at
}

fn parse(data: &[u8], at: usize) -> Option<(&[u8], usize)> {
    let head = data.get(at..at + HEAD)?;
    let size = u32::from_le_bytes(head[..4].try_into().ok()?) as usize;
    let sum = u32::from_le_bytes(head[4..].try_into().ok()?);
    let payload = data.get(at + HEAD..at + HEAD + size)?;
    // A zeroed tail has a valid checksum for an empty payload.
    (size > 0 && crc32c::crc32c(payload) == sum).then_some((payload, at + HEAD + size))
}

impl Log {
    pub fn open(data: &Path, limit: u64, faults: &crate::faults::Faults) -> Result<Self> {
        let dir = data.join("log");
        std::fs::create_dir_all(&dir)?;
        let (position, slot, committed) = open_position(&dir)?;
        let mut base = match segments(&dir)?.last() {
            Some(base) => *base,
            None => create(&dir, committed)?,
        };
        let writable = |base| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(segment(&dir, base))
        };
        let mut file = writable(base)?;
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        let mut length = valid(&data) as u64;
        if length < data.len() as u64 {
            eprintln!(
                "standin: cut {} bytes of a torn write",
                data.len() as u64 - length
            );
            file.set_len(length)?;
        }
        if base + length < committed {
            eprintln!(
                "standin: the log ends at {}, before the position {committed}",
                base + length
            );
            base = create(&dir, committed)?;
            length = 0;
            file = writable(base)?;
        }
        file.seek(SeekFrom::Start(length))?;
        // What survived may only be in the page cache.
        file.sync_all()?;
        sync_dir(&dir)?;
        let (publish, end) = watch::channel(base + length);
        let (queue, inbox) = mpsc::sync_channel(4096);
        let writer = Writer {
            dir: dir.clone(),
            file,
            base,
            length,
            fsync: !faults.ack_before_fsync,
        };
        let slow = faults.ack_before_store;
        std::thread::spawn(move || writer.run(&inbox, &publish, slow));
        Ok(Self {
            dir,
            queue,
            end,
            committed: Arc::new(AtomicU64::new(committed)),
            position: Mutex::new((position, slot)),
            limit,
            ack_before_store: slow,
        })
    }

    /// Returns once the frames are durable.
    pub async fn append(&self, frames: Vec<u8>) -> Result<(), Full> {
        if *self.end.borrow() - self.committed() > self.limit {
            return Err(Full);
        }
        let (done, wait) = oneshot::channel();
        let done = (!self.ack_before_store).then_some(done);
        let early = done.is_none();
        self.queue
            .try_send(Append { frames, done })
            .map_err(|_| Full)?;
        if early {
            return Ok(());
        }
        wait.await.unwrap_or(Err(Full))
    }

    pub fn committed(&self) -> u64 {
        self.committed.load(Ordering::Acquire)
    }

    /// Payloads from the committed position on, and where they end. Waits for data.
    pub async fn read(&self, max_bytes: usize) -> Result<(Vec<Vec<u8>>, u64)> {
        let from = self.committed();
        let mut end = self.end.clone();
        let end = *end.wait_for(|end| *end > from).await?;
        let base = segments(&self.dir)?
            .into_iter()
            .rfind(|base| *base <= from)
            .context("no segment")?;
        let mut file = File::open(segment(&self.dir, base))?;
        file.seek(SeekFrom::Start(from - base))?;
        let mut data = Vec::new();
        // Nothing that is not durable yet. A frame can be larger than `max_bytes`.
        let mut file = file.take((end - from).min(max_bytes as u64));
        file.read_to_end(&mut data)?;
        if parse(&data, 0).is_none() {
            file.set_limit((end - from).saturating_sub(data.len() as u64));
            file.read_to_end(&mut data)?;
        }
        let (mut at, mut all) = (0, Vec::new());
        while at < max_bytes {
            let Some((payload, next)) = parse(&data, at) else {
                break;
            };
            all.push(payload.to_vec());
            at = next;
        }
        let next = if at == 0 {
            // End of this segment: go on in the next one.
            let after = segments(&self.dir)?.into_iter().find(|other| *other > base);
            after.context("damaged log")?
        } else {
            from + at as u64
        };
        Ok((all, next))
    }

    /// Durably moves the position and deletes segments that are done.
    pub fn commit(&self, next: u64) -> Result<()> {
        let mut guard = self.position.lock().unwrap_or_else(PoisonError::into_inner);
        let (file, count) = &mut *guard;
        *count += 1;
        let mut slot = [0u8; SLOT];
        slot[..8].copy_from_slice(&count.to_le_bytes());
        slot[8..16].copy_from_slice(&next.to_le_bytes());
        let sum = crc32c::crc32c(&slot[..16]);
        slot[16..20].copy_from_slice(&sum.to_le_bytes());
        // Two places in turn, so that a torn write leaves the older one.
        file.seek(SeekFrom::Start((*count % 2) * 4096))?;
        file.write_all(&slot)?;
        file.sync_data()?;
        self.committed.store(next, Ordering::Release);
        let all = segments(&self.dir)?;
        for pair in all.windows(2) {
            if pair[1] <= next {
                std::fs::remove_file(segment(&self.dir, pair[0]))?;
            }
        }
        Ok(())
    }
}

fn open_position(dir: &Path) -> Result<(File, u64, u64)> {
    let path = dir.join("position");
    let mut data = Vec::new();
    if !path.exists() {
        let temporary = dir.join("position.new");
        let mut file = File::create(&temporary)?;
        file.write_all(&[0; 8192])?;
        file.sync_all()?;
        std::fs::rename(temporary, &path)?;
        sync_dir(dir)?;
    }
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    file.read_to_end(&mut data)?;
    let mut best = (0, 0);
    for start in [0, 4096] {
        let Some(slot) = data.get(start..start + SLOT) else {
            continue;
        };
        let number = |at: usize| slot[at..at + 8].try_into().map(u64::from_le_bytes);
        let sum = crc32c::crc32c(&slot[..16]).to_le_bytes();
        if slot[16..20] == sum && slot[..8] != [0; 8] {
            best = best.max((number(0)?, number(8)?));
        }
    }
    Ok((file, best.0, best.1))
}

impl Writer {
    fn run(mut self, inbox: &mpsc::Receiver<Append>, publish: &watch::Sender<u64>, slow: bool) {
        while let Ok(first) = inbox.recv() {
            if slow {
                std::thread::sleep(Duration::from_millis(500));
            }
            let mut data = first.frames;
            let mut waiting = vec![first.done];
            while data.len() < 8 << 20 {
                let Ok(next) = inbox.try_recv() else { break };
                data.extend_from_slice(&next.frames);
                waiting.push(next.done);
            }
            let result = self.write(&data);
            if let Err(error) = &result {
                eprintln!("standin: log is full: {error}");
            } else {
                publish.send_replace(self.base + self.length);
            }
            for done in waiting.into_iter().flatten() {
                let _ = done.send(result.as_ref().map(|_| ()).map_err(|_| Full));
            }
        }
    }

    fn write(&mut self, data: &[u8]) -> std::io::Result<()> {
        if self.length >= SEGMENT {
            let base = self.base + self.length;
            // A file left by an earlier try has no valid data.
            let file = File::create(segment(&self.dir, base))?;
            file.sync_all()?;
            sync_dir(&self.dir)?;
            (self.file, self.base, self.length) = (file, base, 0);
        }
        let written = self.file.write_all(data);
        if let Err(error) = written {
            // The part that was written must not stay before later frames.
            self.file.set_len(self.length)?;
            self.file.seek(SeekFrom::Start(self.length))?;
            return Err(error);
        }
        if self.fsync
            && let Err(error) = self.file.sync_data()
        {
            // The page cache may now claim to be clean. Only a restart helps.
            eprintln!("standin: fsync failed: {error}");
            std::process::exit(1);
        }
        self.length += data.len() as u64;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_torn_tail_is_cut() {
        let mut data = Vec::new();
        frame(&mut data, b"one");
        frame(&mut data, b"two");
        let whole = data.len();
        for extra in [&b"\x05\0\0\0"[..], &[0; 64], b"\x03\0\0\0\0\0\0\0abc"] {
            let mut torn = data.clone();
            torn.extend_from_slice(extra);
            assert_eq!(valid(&torn), whole);
        }
        assert_eq!(valid(&data[..whole - 1]), HEAD + 3);
    }
}
