//! The thread that stores the consumer positions of one stream. It handles calls
//! strictly in order, so a call that was given up cannot take effect after a later
//! one.

use std::collections::btree_map::Entry;
use std::io;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use app_core::log::{Consumer, LogError, Offset, Position, Start};

use super::positions::{Consumers, PositionsFile, SaveError, Saved, Stored};
use super::stream::Shared;

/// How often segments are deleted whose retention ended.
const HOUSEKEEPING: Duration = Duration::from_secs(60);

pub(super) type Job = Box<dyn FnOnce(&mut Keeper) + Send>;

pub(super) struct Keeper {
    pub shared: Arc<Shared>,
    pub id: String,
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
        let (deleted, end) = {
            let state = self.shared.state();
            (state.deleted, state.end)
        };
        let stored = Stored {
            end,
            deleted,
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
        // Otherwise the next process would not see this.
        if !(self.file.exists()? && self.shared.is_in_place()?) {
            let message = "the log directory was moved or deleted";
            return Err(io::Error::new(io::ErrorKind::NotFound, message));
        }
        self.uncertain = false;
        self.consumers = stored.consumers;
        let floors = self.consumers.iter();
        let floors = floors.map(|(name, s)| (name.clone(), s.position.committed));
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

    fn change(&mut self, consumer: Consumer, to: Option<Saved>) -> io::Result<()> {
        let mut consumers = self.consumers.clone();
        match to {
            Some(saved) => consumers.insert(consumer.name().to_owned(), saved),
            None => consumers.remove(consumer.name()),
        };
        self.save(consumers)
    }

    pub fn position(&mut self, consumer: Consumer) -> Result<Position, LogError> {
        self.settle()?;
        let saved = self.consumers.get(consumer.name());
        saved.map(|s| s.position).ok_or(LogError::NotRegistered)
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
        let saved = Saved::committed(committed);
        let position = saved.position;
        self.change(consumer, Some(saved))?;
        Ok(position)
    }

    pub fn unregister(&mut self, consumer: Consumer) -> Result<(), LogError> {
        match self.position(consumer) {
            Err(LogError::NotRegistered) => Ok(()),
            Err(error) => Err(error),
            Ok(_) => Ok(self.change(consumer, None)?),
        }
    }

    pub fn prepare(&mut self, consumer: Consumer, requested: Offset) -> Result<String, LogError> {
        let position = self.position(consumer)?;
        if position.prepared == Some(requested) {
            // The id may have been replaced since.
            let saved = self.consumers.get(consumer.name());
            let id = saved.map_or("", |saved| saved.prepared_under.as_str());
            return Ok(self.token(consumer, id, position.committed, requested));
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
        let to = Saved {
            position: Position {
                prepared,
                ..position
            },
            prepared_under: self.id.clone(),
        };
        self.change(consumer, Some(to))?;
        Ok(self.token(consumer, &self.id, position.committed, requested))
    }

    fn token(&self, consumer: Consumer, id: &str, start: Offset, end: Offset) -> String {
        let stream = self.shared.stream.name();
        format!("{id}:{stream}:{}:{start}-{end}", consumer.name())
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
        let to = Saved::committed(requested);
        if to.position == position {
            return Ok(());
        }
        Ok(self.change(consumer, Some(to))?)
    }
}
