//! What the generator sent and what the server promised. 32 bytes per event, so
//! that a long run costs little: kind, state, HTTP status, milliseconds since the
//! start, number, uuid. Little endian.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;

use uuid::Uuid;

pub const RECORD: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Event = 0,
    /// The number is that of the recording.
    Replay = 1,
    /// Two persons merged into one: all their events, or none.
    Pair = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// The server said that it has the event: it must be there exactly once.
    Acknowledged = 1,
    /// Given up without an acknowledgement: it may be there, but only once.
    Open = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub kind: Kind,
    pub state: State,
    pub http: u16,
    pub at_ms: u32,
    pub number: u64,
    pub uuid: Uuid,
}

impl Entry {
    fn encode(&self) -> [u8; RECORD] {
        let mut out = [0; RECORD];
        out[0] = self.kind as u8;
        out[1] = self.state as u8;
        out[2..4].copy_from_slice(&self.http.to_le_bytes());
        out[4..8].copy_from_slice(&self.at_ms.to_le_bytes());
        out[8..16].copy_from_slice(&self.number.to_le_bytes());
        out[16..].copy_from_slice(self.uuid.as_bytes());
        out
    }

    fn decode(raw: &[u8; RECORD]) -> io::Result<Self> {
        let bad = |what| Err(io::Error::new(io::ErrorKind::InvalidData, what));
        let kind = match raw[0] {
            0 => Kind::Event,
            1 => Kind::Replay,
            2 => Kind::Pair,
            _ => return bad("unknown kind"),
        };
        let state = match raw[1] {
            1 => State::Acknowledged,
            2 => State::Open,
            _ => return bad("unknown state"),
        };
        let mut number = [0; 8];
        number.copy_from_slice(&raw[8..16]);
        let mut uuid = [0; 16];
        uuid.copy_from_slice(&raw[16..]);
        Ok(Self {
            kind,
            state,
            http: u16::from_le_bytes([raw[2], raw[3]]),
            at_ms: u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]),
            number: u64::from_le_bytes(number),
            uuid: Uuid::from_bytes(uuid),
        })
    }
}

pub struct Writer(BufWriter<File>);

impl Writer {
    pub fn create(path: &Path) -> io::Result<Self> {
        Ok(Self(BufWriter::new(File::create(path)?)))
    }

    pub fn add(&mut self, entry: &Entry) -> io::Result<()> {
        self.0.write_all(&entry.encode())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

pub fn read(path: &Path) -> io::Result<Vec<Entry>> {
    let file = File::open(path)?;
    let size = file.metadata()?.len() as usize;
    if !size.is_multiple_of(RECORD) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "torn ledger"));
    }
    let mut reader = BufReader::new(file);
    let mut raw = [0; RECORD];
    let mut entries = Vec::with_capacity(size / RECORD);
    for _ in 0..size / RECORD {
        reader.read_exact(&mut raw)?;
        entries.push(Entry::decode(&raw)?);
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_survive() {
        let entry = Entry {
            kind: Kind::Replay,
            state: State::Open,
            http: 503,
            at_ms: 70_000,
            number: u64::MAX - 1,
            uuid: Uuid::from_u128(0x1234_5678 << 90 | 7),
        };
        assert_eq!(Entry::decode(&entry.encode()).unwrap(), entry);
        assert!(Entry::decode(&[9; RECORD]).is_err());
    }
}
