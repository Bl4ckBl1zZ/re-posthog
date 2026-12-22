//! The format of a segment file: records one after another, nothing else.
//!
//! | Bytes | Field |
//! |---|---|
//! | 8 | marker: random per segment, also in the file name |
//! | 8 | offset |
//! | 8 | time of the write, in ms since 1970 |
//! | 8 | running time of the log, in ms, see `EndFile` |
//! | 4 | index in its group commit |
//! | 4 | number of records in that group commit |
//! | 4 | payload length |
//! | 4 | crc32c of the payload |
//! | 4 | crc32c of the 48 bytes above |
//!
//! All numbers are little-endian. After a damaged header the reader searches for
//! the next one, which says how many records are missing. A payload that contains
//! something like a header cannot mislead it, since nobody outside knows the marker.
//!
//! A group commit starts only after the previous one is durable. So a record
//! proves that everything before its own group commit was durable.

use std::io;
use std::ops::Range;

use app_core::log::{MAX_RECORD_BYTES, Offset};
use bytes::Bytes;

use super::fs::{File, read_or_zero};
use super::patience::Patience;

pub(super) const HEADER: usize = 52;
const CHUNK: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Header {
    pub offset: Offset,
    pub time: u64,
    pub running: u64,
    pub index: u32,
    pub count: u32,
    pub len: u32,
    pub crc: u32,
}

impl Header {
    pub fn encode(&self, marker: u64) -> [u8; HEADER] {
        let mut out = [0; HEADER];
        out[..8].copy_from_slice(&marker.to_le_bytes());
        out[8..16].copy_from_slice(&self.offset.to_le_bytes());
        out[16..24].copy_from_slice(&self.time.to_le_bytes());
        out[24..32].copy_from_slice(&self.running.to_le_bytes());
        out[32..36].copy_from_slice(&self.index.to_le_bytes());
        out[36..40].copy_from_slice(&self.count.to_le_bytes());
        out[40..44].copy_from_slice(&self.len.to_le_bytes());
        out[44..48].copy_from_slice(&self.crc.to_le_bytes());
        let crc = crc32c::crc32c(&out[..48]);
        out[48..].copy_from_slice(&crc.to_le_bytes());
        out
    }

    pub fn decode(marker: u64, bytes: &[u8]) -> Option<Self> {
        let header = Self {
            offset: u64_at(bytes, 8),
            time: u64_at(bytes, 16),
            running: u64_at(bytes, 24),
            index: u32_at(bytes, 32),
            count: u32_at(bytes, 36),
            len: u32_at(bytes, 40),
            crc: u32_at(bytes, 44),
        };
        let valid = u64_at(bytes, 0) == marker
            && u32_at(bytes, 48) == crc32c::crc32c(&bytes[..48])
            && header.len as usize <= MAX_RECORD_BYTES
            && header.index < header.count
            && header.offset >= u64::from(header.index);
        valid.then_some(header)
    }

    /// Bytes in the file, with the payload.
    pub fn size(&self) -> u64 {
        HEADER as u64 + u64::from(self.len)
    }

    /// Offsets of its group commit.
    pub fn group(&self) -> Range<Offset> {
        let start = self.offset - u64::from(self.index);
        start..start + u64::from(self.count)
    }
}

pub(super) fn u32_at(bytes: &[u8], at: usize) -> u32 {
    let mut out = [0; 4];
    out.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(out)
}

pub(super) fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut out = [0; 8];
    out.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(out)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Found {
    /// The scanner stands on it. Go on with `skip`, `check` or `load`.
    Header(Header),
    /// The scanner is behind it.
    Lost(Range<Offset>, &'static str),
    End,
}

/// `end` when the number of records in a segment is not known. A damaged tail is
/// then lost up to this offset.
pub(super) const UNKNOWN: Offset = Offset::MAX;

/// Walks through one segment.
pub(super) struct Scanner<'a> {
    file: &'a dyn File,
    marker: u64,
    /// Offset that is expected at `pos`.
    pub next: Offset,
    pub pos: u64,
    end: Offset,
    len: u64,
    buf: Vec<u8>,
    buf_pos: u64,
    /// Without it, what cannot be read counts as damaged at once.
    patience: Option<(&'a Patience, Offset)>,
    /// Some of the file could not be read.
    pub unreadable: bool,
}

impl<'a> Scanner<'a> {
    pub fn new(
        file: &'a dyn File,
        marker: u64,
        (next, pos): (Offset, u64),
        end: Offset,
        len: u64,
    ) -> Self {
        Self {
            file,
            marker,
            next,
            pos,
            end,
            len,
            buf: Vec::new(),
            buf_pos: 0,
            patience: None,
            unreadable: false,
        }
    }

    /// Makes reads fail for a while where the disk fails. `base` is the segment.
    pub fn patient(mut self, patience: &'a Patience, base: Offset) -> Self {
        self.patience = Some((patience, base));
        self
    }

    fn fill(&mut self, buf: &mut [u8], pos: u64) -> io::Result<()> {
        self.unreadable |= match self.patience {
            Some((patience, base)) => patience.read(self.file, base, buf, pos)?,
            None => read_or_zero(self.file, buf, pos)?,
        };
        Ok(())
    }

    /// Up to `want` bytes at `pos`, fewer only at the end of the file.
    fn bytes(&mut self, pos: u64, want: usize) -> io::Result<&[u8]> {
        let left = self.len.saturating_sub(pos);
        let want = want.min(usize::try_from(left).unwrap_or(usize::MAX));
        let have = self.buf_pos..self.buf_pos + self.buf.len() as u64;
        if pos < have.start || pos + want as u64 > have.end {
            let size = CHUNK
                .max(want)
                .min(usize::try_from(left).unwrap_or(usize::MAX));
            let mut buf = std::mem::take(&mut self.buf);
            buf.clear();
            buf.resize(size, 0);
            self.fill(&mut buf, pos)?;
            (self.buf, self.buf_pos) = (buf, pos);
        }
        let at = usize::try_from(pos - self.buf_pos).unwrap_or(usize::MAX);
        Ok(&self.buf[at..at + want])
    }

    fn fits(&self, header: &Header, pos: u64) -> bool {
        header.offset >= self.next && header.offset < self.end && pos + header.size() <= self.len
    }

    pub fn find(&mut self) -> io::Result<Found> {
        if self.next >= self.end {
            return Ok(Found::End);
        }
        if self.pos >= self.len {
            if self.end == UNKNOWN {
                return Ok(Found::End);
            }
            return Ok(self.lost_until(self.end, "the segment file ends too early"));
        }
        let (marker, pos) = (self.marker, self.pos);
        let bytes = self.bytes(pos, HEADER)?;
        let header = (bytes.len() == HEADER)
            .then(|| Header::decode(marker, bytes))
            .flatten();
        let (header, reason) = match header.filter(|h| self.fits(h, pos)) {
            Some(header) => (Some(header), "records are missing in the segment file"),
            None => (self.search()?, "a record header is damaged"),
        };
        Ok(match header {
            Some(header) if header.offset == self.next => Found::Header(header),
            Some(header) => self.lost_until(header.offset, reason),
            None => {
                self.pos = self.len;
                self.lost_until(self.end, reason)
            }
        })
    }

    fn lost_until(&mut self, offset: Offset, reason: &'static str) -> Found {
        let from = std::mem::replace(&mut self.next, offset);
        Found::Lost(from..offset, reason)
    }

    /// Moves to the next intact header after the current position.
    fn search(&mut self) -> io::Result<Option<Header>> {
        let marker = self.marker;
        let first = marker.to_le_bytes()[0];
        let mut from = self.pos + 1;
        loop {
            let bytes = self.bytes(from, CHUNK)?;
            if bytes.len() < HEADER {
                return Ok(None);
            }
            let starts = bytes.len() - HEADER + 1;
            let mut at = 0;
            let mut found = None;
            while let Some(n) = bytes[at..starts].iter().position(|&b| b == first) {
                at += n;
                if let Some(header) = Header::decode(marker, &bytes[at..at + HEADER]) {
                    found = Some(header);
                    break;
                }
                at += 1;
            }
            match found {
                Some(header) if self.fits(&header, from + at as u64) => {
                    self.pos = from + at as u64;
                    return Ok(Some(header));
                }
                Some(_) => from += at as u64 + 1,
                None => from += starts as u64,
            }
        }
    }

    pub fn skip(&mut self, header: &Header) {
        self.pos += header.size();
        self.next = header.offset + 1;
    }

    /// Goes past the record, and tells whether its payload is intact.
    pub fn check(&mut self, header: &Header) -> io::Result<bool> {
        let mut pos = self.pos + HEADER as u64;
        let mut left = header.len as usize;
        let mut crc = 0;
        while left > 0 {
            let bytes = self.bytes(pos, left.min(CHUNK))?;
            crc = crc32c::crc32c_append(crc, bytes);
            let n = bytes.len();
            left -= n;
            pos += n as u64;
        }
        self.skip(header);
        Ok(crc == header.crc)
    }

    /// Goes past the record and returns its payload, or `None` if it is damaged.
    pub fn load(&mut self, header: &Header) -> io::Result<Option<Bytes>> {
        let (pos, len) = (self.pos + HEADER as u64, header.len as usize);
        let payload = if len <= CHUNK {
            Bytes::copy_from_slice(self.bytes(pos, len)?)
        } else {
            let mut payload = vec![0; len];
            self.fill(&mut payload, pos)?;
            payload.into()
        };
        self.skip(header);
        Ok((crc32c::crc32c(&payload) == header.crc).then_some(payload))
    }
}
