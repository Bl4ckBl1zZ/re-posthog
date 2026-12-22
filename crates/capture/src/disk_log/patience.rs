//! A disk can fail to read something for a while, for instance while its cable, its
//! controller or its network recovers. Records are lost only if that goes on.

use std::collections::BTreeMap;
use std::io;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use app_core::log::Offset;

use super::fs::{BLOCK, File, read_blocks, read_full};
use super::stream::lock;

/// Places to remember. A reader stops at the first ones, so there are never many.
const MAX_PLACES: usize = 4096;
/// Instead of a block, for a whole file.
const FILE: u64 = u64::MAX;

pub(super) struct Patience {
    limit: Duration,
    /// First failure, by segment and block. Readable again means forgotten.
    failing: Mutex<BTreeMap<(Offset, u64), Instant>>,
}

impl Patience {
    pub fn new(limit: Duration) -> Self {
        Self {
            limit,
            failing: Mutex::default(),
        }
    }

    /// Returns whether it has failed for long enough to give up.
    fn failed(&self, place: (Offset, u64)) -> bool {
        let mut failing = lock(&self.failing);
        let since = *failing.entry(place).or_insert_with(Instant::now);
        if failing.len() > MAX_PLACES {
            failing.pop_last();
        }
        since.elapsed() >= self.limit
    }

    fn works(&self, place: (Offset, u64)) {
        lock(&self.failing).remove(&place);
    }

    /// Opens the file of a segment. `None` if it has been missing for too long.
    pub fn open<T>(&self, base: Offset, result: io::Result<T>) -> io::Result<Option<T>> {
        match result {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if self.failed((base, FILE)) {
                    return Ok(None);
                }
                let message = "a log segment is missing; trying again for some minutes";
                Err(io::Error::new(error.kind(), message))
            }
            result => {
                if result.is_ok() {
                    self.works((base, FILE));
                }
                result.map(Some)
            }
        }
    }

    /// Like `read_or_zero`, but fails until a block was unreadable for long enough.
    pub fn read(
        &self,
        file: &dyn File,
        base: Offset,
        buf: &mut [u8],
        pos: u64,
    ) -> io::Result<bool> {
        let mut waiting = None;
        // Goes through all blocks, so that their time runs together.
        let failed = read_blocks(file, buf, pos, |block, at| {
            let place = (base, at / BLOCK as u64);
            match read_full(file, block, at) {
                Ok(()) => {
                    self.works(place);
                    Ok(true)
                }
                Err(error) => {
                    if !self.failed(place) {
                        waiting = Some(error);
                    }
                    Ok(false)
                }
            }
        })?;
        match waiting {
            Some(error) => Err(error),
            None => Ok(failed),
        }
    }
}
