//! The thread that stores the consumer positions of one stream. It handles calls
//! strictly in order, so a call that was given up cannot take effect after a later
//! one.

use std::collections::btree_map::Entry;
use std::io;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use app_core::log::{Consumer, LogError, Offset, Position, Start};

use super::positions::{Consumers, PositionsFile, SaveError, Stored};
use super::stream::Shared;

/// How often segments are deleted whose retention ended.
const HOUSEKEEPING: Duration = Duration::from_secs(60);

pub(super) type Job = Box<dyn FnOnce(&mut Keeper) + Send>;

pub(super) struct Keeper {
    pub shared: Arc<Shared>,
    pub file: PositionsFile,
    pub consumers: Consumers,
    /// A change failed, so the disk may have it or not.
    pub uncertain: bool,
}

impl Drop for Keeper {
    fn drop(&mut self) {
        let what = "the thread for log positions has crashed";
        self.shared.failure.set_if_panicking(what);
    }
}

impl Keeper {
    pub fn run(mut self, jobs: &Receiver<Job>) {
        loop {
            self.shared.delete_expired();
            match jobs.recv_timeout(HOUSEKEEPING) {
                Ok(job) => job(&mut self),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn save(&mut self, consumers: Consumers) -> io::Result<()> {
        let (first, end) = {
            let state = self.shared.state();
            (state.first, state.end)
        };
        let stored = Stored {
            end,
            first,
            consumers,
        };
        self.uncertain = true;
        if let Err(error) = self.file.save(&stored) {
            if let SaveError::Sync(error) = &error {
                let what = "sync of the positions failed";
                self.shared.failure.set(what, error);
            }
            return Err(error.into());
        }
        self.uncertain = false;
        self.consumers = stored.consumers;
        let floors = self.consumers.iter();
        let floors = floors.map(|(name, p)| (name.clone(), p.committed));
        let mut state = self.shared.state();
        state.floors = floors.collect();
        state.positions = self.consumers.clone();
        Ok(())
    }

    /// After a failed change, first makes sure that it did not happen.
    fn settle(&mut self) -> io::Result<()> {
        if self.uncertain {
            self.save(self.consumers.clone())?;
        }
        Ok(())
    }

    fn change(&mut self, consumer: Consumer, to: Option<Position>) -> io::Result<()> {
        let mut consumers = self.consumers.clone();
        match to {
            Some(position) => consumers.insert(consumer.name().to_owned(), position),
            None => consumers.remove(consumer.name()),
        };
        self.save(consumers)
    }

    pub fn position(&mut self, consumer: Consumer) -> Result<Position, LogError> {
        self.settle()?;
        let position = self.consumers.get(consumer.name()).copied();
        position.ok_or(LogError::NotRegistered)
    }

    pub fn register(&mut self, consumer: Consumer, start: Start) -> Result<Position, LogError> {
        match self.position(consumer) {
            Err(LogError::NotRegistered) => self.start(consumer, start),
            result => result,
        }
    }

    pub fn reset(&mut self, consumer: Consumer, start: Start) -> Result<Position, LogError> {
        self.position(consumer)?;
        self.start(consumer, start)
    }

    fn start(&mut self, consumer: Consumer, start: Start) -> Result<Position, LogError> {
        let committed = {
            // From here on nothing at or after the new position is deleted.
            let mut state = self.shared.state();
            let (first, end) = (state.first, state.end);
            let requested = match start {
                Start::Oldest => first,
                Start::End => end,
                Start::At(offset) => offset,
            };
            if requested < first || requested > end {
                return Err(LogError::OutOfRange {
                    requested,
                    first,
                    end,
                });
            }
            match state.floors.entry(consumer.name().to_owned()) {
                Entry::Vacant(floor) => {
                    floor.insert(requested);
                }
                Entry::Occupied(mut floor) => {
                    let lower = requested.min(*floor.get());
                    floor.insert(lower);
                }
            }
            requested
        };
        let position = Position {
            committed,
            prepared: None,
        };
        self.change(consumer, Some(position))?;
        Ok(position)
    }

    pub fn unregister(&mut self, consumer: Consumer) -> Result<(), LogError> {
        match self.position(consumer) {
            Err(LogError::NotRegistered) => Ok(()),
            Err(error) => Err(error),
            Ok(_) => Ok(self.change(consumer, None)?),
        }
    }

    pub fn prepare(&mut self, consumer: Consumer, requested: Offset) -> Result<(), LogError> {
        let position = self.position(consumer)?;
        if position.prepared == Some(requested) {
            return Ok(());
        }
        let end = self.shared.state().end;
        if position.prepared.is_some() || requested <= position.committed || requested > end {
            return Err(LogError::InvalidPosition {
                requested,
                position,
                end,
            });
        }
        let prepared = Some(requested);
        let to = Position {
            prepared,
            ..position
        };
        Ok(self.change(consumer, Some(to))?)
    }

    pub fn commit(&mut self, consumer: Consumer, requested: Offset) -> Result<(), LogError> {
        let position = self.position(consumer)?;
        let end = self.shared.state().end;
        let other = position.prepared.is_some_and(|end| end != requested);
        if other || requested < position.committed || requested > end {
            return Err(LogError::InvalidPosition {
                requested,
                position,
                end,
            });
        }
        let to = Position {
            committed: requested,
            prepared: None,
        };
        if to == position {
            return Ok(());
        }
        Ok(self.change(consumer, Some(to))?)
    }
}
