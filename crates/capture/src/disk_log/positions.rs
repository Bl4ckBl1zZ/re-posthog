//! Two small files per stream that are only ever overwritten in place, so they
//! need no new space on a full disk.
//!
//! `positions` has two copies of the consumer positions. Each change writes and
//! syncs one copy, then the other. So one is always intact, and damage to one
//! later loses nothing.
//!
//! `end` has the end of the stream, written after each group commit. It tells
//! recovery whether a damaged tail was ever acknowledged. It is written without
//! waiting for a sync, so it may lag behind, but it is never ahead. It also has the
//! running time of the log: how long processes have had it open, all together.
//! Retention uses that instead of the clock, which can be wrong or jump.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io::{self, ErrorKind};

use app_core::log::{Offset, Position};

use super::fs::{File, read_or_zero, write_all};
use super::record::{u32_at, u64_at};

const SLOT: usize = 4096;
const STRIDE: usize = 16 * 1024;
const MAGIC: &[u8; 8] = b"logpos01";

/// Keyed by name, so that a consumer from another version is kept, not dropped.
pub(super) type Consumers = BTreeMap<String, Saved>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Saved {
    pub position: Position,
    /// The log id when the batch was prepared; empty if there is no batch.
    pub prepared_under: String,
}

impl Saved {
    pub fn committed(committed: Offset) -> Self {
        let prepared = None;
        Self {
            position: Position {
                committed,
                prepared,
            },
            prepared_under: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Stored {
    /// End of the stream when this was written.
    pub end: Offset,
    /// Everything before this was read by all consumers and deleted. A file can come
    /// back if the sync after its deletion failed.
    pub deleted: Offset,
    pub consumers: Consumers,
}

struct Copy {
    sequence: u64,
    /// It was the second copy of its change, so the other one was durable.
    second: bool,
    stored: Stored,
}

impl Copy {
    fn encode(&self) -> io::Result<Vec<u8>> {
        let mut out = MAGIC.to_vec();
        out.extend(self.sequence.to_le_bytes());
        out.push(self.second.into());
        out.extend(self.stored.end.to_le_bytes());
        out.extend(self.stored.deleted.to_le_bytes());
        out.push(self.stored.consumers.len().try_into().map_err(too_many)?);
        for (name, saved) in &self.stored.consumers {
            let position = saved.position;
            out.push(name.len().try_into().map_err(too_many)?);
            out.extend(name.as_bytes());
            out.extend(position.committed.to_le_bytes());
            out.push(position.prepared.is_some().into());
            out.extend(position.prepared.unwrap_or(0).to_le_bytes());
            let id = &saved.prepared_under;
            out.push(id.len().try_into().map_err(too_many)?);
            out.extend(id.as_bytes());
        }
        if out.len() > SLOT - 4 {
            return Err(too_many(()));
        }
        out.resize(SLOT - 4, 0);
        out.extend(crc32c::crc32c(&out).to_le_bytes());
        Ok(out)
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let (body, crc) = bytes.split_at(SLOT - 4);
        if !body.starts_with(MAGIC) || u32_at(crc, 0) != crc32c::crc32c(body) {
            return None;
        }
        let mut at = 34;
        let mut consumers = Consumers::new();
        for _ in 0..body[33] {
            let name = at + 1..at + 1 + usize::from(body[at]);
            let id = name.end + 18..name.end + 18 + usize::from(body[name.end + 17]);
            at = id.end;
            let position = Position {
                committed: u64_at(body, name.end),
                prepared: (body[name.end + 8] == 1).then(|| u64_at(body, name.end + 9)),
            };
            let name = std::str::from_utf8(&body[name]).ok()?;
            let prepared_under = std::str::from_utf8(&body[id]).ok()?.to_owned();
            let saved = Saved {
                position,
                prepared_under,
            };
            consumers.insert(name.to_owned(), saved);
        }
        Some(Self {
            sequence: u64_at(body, 8),
            second: body[16] == 1,
            stored: Stored {
                end: u64_at(body, 17),
                deleted: u64_at(body, 25),
                consumers,
            },
        })
    }
}

fn too_many<E>(_: E) -> io::Error {
    io::Error::other("too many consumers for the positions file")
}

/// Why a position could not be stored.
#[derive(Debug)]
pub(super) enum SaveError {
    Write(io::Error),
    Sync(io::Error),
}

impl From<SaveError> for io::Error {
    fn from(error: SaveError) -> Self {
        match error {
            SaveError::Write(e) | SaveError::Sync(e) => e,
        }
    }
}

pub(super) struct PositionsFile {
    file: Box<dyn File>,
    sequence: u64,
    /// Which copy to overwrite first. The other one is durable.
    first: usize,
}

impl PositionsFile {
    /// Fills and syncs a new file.
    pub fn init(file: &dyn File) -> io::Result<()> {
        write_all(file, &vec![0; 2 * STRIDE], 0)?;
        for slot in 0..2 {
            let copy = Copy {
                sequence: 0,
                second: slot == 1,
                stored: Stored::default(),
            };
            write_all(file, &copy.encode()?, (slot * STRIDE) as u64)?;
        }
        file.sync()
    }

    /// Only reads, for a file that nobody is changing.
    pub fn read(file: &dyn File) -> io::Result<Stored> {
        Ok(Self::newest(file)?.1.stored)
    }

    /// The newest copy, and which one to overwrite first.
    fn newest(file: &dyn File) -> io::Result<(usize, Copy)> {
        let read = |slot: usize| -> io::Result<Option<Copy>> {
            let mut bytes = vec![0; SLOT];
            read_or_zero(file, &mut bytes, (slot * STRIDE) as u64)?;
            Ok(Copy::decode(&bytes))
        };
        // The newest copy may not be durable, but then the other one is. So
        // overwrite the newest first, or the damaged one if there is one.
        Ok(match (read(0)?, read(1)?) {
            (None, None) => {
                let message = "both copies of the consumer positions are damaged";
                return Err(io::Error::new(ErrorKind::InvalidData, message));
            }
            (Some(a), None) => (1, a),
            (None, Some(b)) => (0, b),
            (Some(a), Some(b)) => match a.sequence.cmp(&b.sequence) {
                Ordering::Greater => (0, a),
                Ordering::Less => (1, b),
                Ordering::Equal if a.second => (0, a),
                Ordering::Equal => (1, b),
            },
        })
    }

    /// Reads the file and makes what it found durable. The previous process may
    /// have stopped before a sync, or after a failed one.
    pub fn open(file: Box<dyn File>) -> io::Result<(Self, Stored)> {
        let (first, copy) = Self::newest(&*file)?;
        let mut this = Self {
            file,
            sequence: copy.sequence,
            first,
        };
        this.save(&copy.stored)?;
        Ok((this, copy.stored))
    }

    /// Whether the file still has a name.
    pub fn exists(&self) -> io::Result<bool> {
        Ok(self.file.links()? > 0)
    }

    /// After an error either state can be on disk. Save again before trusting it.
    pub fn save(&mut self, stored: &Stored) -> Result<(), SaveError> {
        self.sequence += 1;
        for second in [false, true] {
            let copy = Copy {
                sequence: self.sequence,
                second,
                stored: stored.clone(),
            };
            let bytes = copy.encode().map_err(SaveError::Write)?;
            let pos = (self.first * STRIDE) as u64;
            write_all(&*self.file, &bytes, pos).map_err(SaveError::Write)?;
            self.file.sync().map_err(SaveError::Sync)?;
            self.first = 1 - self.first;
        }
        Ok(())
    }
}

const END_MAGIC: &[u8; 8] = b"logend01";
/// Within one sector, which a disk writes completely or not at all.
const END_SLOT: usize = 28;
const END_STRIDE: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct End {
    pub offset: Offset,
    /// In milliseconds.
    pub running: u64,
}

/// Has two slots that are written in turn.
pub(super) struct EndFile {
    file: Box<dyn File>,
    slot: usize,
}

impl EndFile {
    /// Fills and syncs a new file.
    pub fn init(file: Box<dyn File>, end: End) -> io::Result<Self> {
        write_all(&*file, &vec![0; 2 * END_STRIDE], 0)?;
        let mut this = Self { file, slot: 0 };
        this.write(end)?;
        this.write(end)?;
        this.sync()?;
        Ok(this)
    }

    /// The slots. A damaged or unreadable one is `None`, and can have been the newer.
    pub fn open(file: Box<dyn File>) -> io::Result<(Self, [Option<End>; 2])> {
        let mut ends = [None; 2];
        for (slot, end) in ends.iter_mut().enumerate() {
            let mut bytes = [0; END_SLOT];
            read_or_zero(&*file, &mut bytes, (slot * END_STRIDE) as u64)?;
            let valid =
                bytes.starts_with(END_MAGIC) && u32_at(&bytes, 24) == crc32c::crc32c(&bytes[..24]);
            *end = valid.then(|| End {
                offset: u64_at(&bytes, 8),
                running: u64_at(&bytes, 16),
            });
        }
        // Overwrite the older one first.
        let slot = usize::from(ends[1] < ends[0]);
        Ok((Self { file, slot }, ends))
    }

    pub fn write(&mut self, end: End) -> io::Result<()> {
        let mut bytes = END_MAGIC.to_vec();
        bytes.extend(end.offset.to_le_bytes());
        bytes.extend(end.running.to_le_bytes());
        bytes.extend(crc32c::crc32c(&bytes).to_le_bytes());
        write_all(&*self.file, &bytes, (self.slot * END_STRIDE) as u64)?;
        self.slot = 1 - self.slot;
        Ok(())
    }

    pub fn sync(&self) -> io::Result<()> {
        self.file.sync()
    }
}
