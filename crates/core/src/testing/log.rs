use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use bytes::Bytes;
use tokio::sync::Notify;
use uuid::Uuid;

use crate::log::{
    Batch, Consumer, DurableLog, Entry, LogError, MAX_RECORD_BYTES, Offset, Position,
    RECORD_OVERHEAD, Record, Start, Stream,
};

#[derive(Default)]
struct StreamState {
    first: Offset,
    /// `None` is a lost record.
    records: VecDeque<Option<Bytes>>,
    consumers: HashMap<Consumer, Position>,
    /// Of the prepared batches.
    tokens: HashMap<Consumer, String>,
}

impl StreamState {
    fn end(&self) -> Offset {
        self.first + self.records.len() as Offset
    }

    fn position(&self, consumer: Consumer) -> Result<Position, LogError> {
        let position = self.consumers.get(&consumer).copied();
        position.ok_or(LogError::NotRegistered)
    }

    fn start(&self, start: Start) -> Result<Position, LogError> {
        let (first, end) = (self.first, self.end());
        let committed = match start {
            Start::Oldest => first,
            Start::End => end,
            Start::At(offset) => offset,
        };
        if committed < first || committed > end {
            let requested = committed;
            return Err(LogError::OutOfRange {
                requested,
                first,
                end,
            });
        }
        let prepared = None;
        Ok(Position {
            committed,
            prepared,
        })
    }

    fn delete_passed(&mut self) {
        let Some(passed) = self.consumers.values().map(|p| p.committed).min() else {
            return;
        };
        while self.first < passed {
            self.records.pop_front();
            self.first += 1;
        }
    }
}

#[derive(Default)]
struct State {
    streams: HashMap<Stream, StreamState>,
    full: bool,
    /// Broken on purpose: lets other appends in between the records of one.
    #[cfg(test)]
    interleave: bool,
}

/// In-memory fake. It deletes records as early as the contract allows. A clone
/// is the same log, as if it had been opened again.
#[derive(Clone)]
pub struct MemoryLog {
    id: Arc<str>,
    state: Arc<Mutex<State>>,
    appended: Arc<Notify>,
}

impl Default for MemoryLog {
    fn default() -> Self {
        // Not a counter: tests in other processes may use the same ClickHouse.
        Self {
            id: format!("memory-{}", Uuid::new_v4().simple()).into(),
            state: Arc::default(),
            appended: Arc::default(),
        }
    }
}

impl MemoryLog {
    fn with<T>(&self, stream: Stream, f: impl FnOnce(&mut StreamState) -> T) -> T {
        f(self
            .state
            .lock()
            .unwrap()
            .streams
            .entry(stream)
            .or_default())
    }

    /// Makes `append` fail with [`LogError::Full`].
    pub fn set_full(&self, full: bool) {
        self.state.lock().unwrap().full = full;
    }

    /// The same log with another id, as after restoring a copy of it.
    pub fn with_new_id(&self) -> Self {
        Self {
            id: Self::default().id,
            ..self.clone()
        }
    }

    /// Turns a stored record into a lost one.
    pub fn lose(&self, stream: Stream, offset: Offset) {
        self.with(stream, |s| {
            let index = usize::try_from(offset - s.first).unwrap();
            s.records[index] = None;
        });
    }
}

#[async_trait]
impl DurableLog for MemoryLog {
    fn log_id(&self) -> &str {
        &self.id
    }

    async fn append(&self, stream: Stream, records: Vec<Bytes>) -> Result<Offset, LogError> {
        if let Some(size) = records
            .iter()
            .map(Bytes::len)
            .find(|&n| n > MAX_RECORD_BYTES)
        {
            let max = MAX_RECORD_BYTES;
            return Err(LogError::TooLarge { size, max });
        }
        if self.state.lock().unwrap().full {
            return Err(LogError::Full);
        }
        #[cfg(test)]
        if self.state.lock().unwrap().interleave {
            let first = self.with(stream, |s| s.end());
            for record in records {
                self.with(stream, |s| s.records.push_back(Some(record)));
                tokio::task::yield_now().await;
            }
            return Ok(first);
        }
        let first = self.with(stream, |s| {
            let first = s.end();
            s.records.extend(records.into_iter().map(Some));
            first
        });
        self.appended.notify_waiters();
        Ok(first)
    }

    async fn read(
        &self,
        stream: Stream,
        from: Offset,
        until: Option<Offset>,
        max_bytes: usize,
    ) -> Result<Batch, LogError> {
        self.with(stream, |s| {
            let (first, end) = (s.first, s.end());
            if from < first || from > end {
                let requested = from;
                return Err(LogError::OutOfRange {
                    requested,
                    first,
                    end,
                });
            }
            let until = until.unwrap_or(end).min(end);
            let mut batch = Batch {
                entries: Vec::new(),
                next: from,
            };
            let mut size = 0;
            while batch.next < until {
                let offset = batch.next;
                let stored = &s.records[usize::try_from(offset - first).unwrap()];
                size += RECORD_OVERHEAD + stored.as_ref().map_or(0, Bytes::len);
                if !batch.entries.is_empty() && size > max_bytes {
                    break;
                }
                batch.entries.push(match stored {
                    Some(payload) => Entry::Record(Record {
                        offset,
                        payload: payload.clone(),
                    }),
                    None => Entry::Lost {
                        offsets: offset..offset + 1,
                        reason: "lost by test".into(),
                    },
                });
                batch.next += 1;
            }
            Ok(batch)
        })
    }

    async fn wait_for(&self, stream: Stream, offset: Offset) -> Result<(), LogError> {
        loop {
            let mut appended = std::pin::pin!(self.appended.notified());
            // Listen before looking, so an append in between is not missed.
            appended.as_mut().enable();
            if self.with(stream, |s| s.end()) > offset {
                return Ok(());
            }
            appended.await;
        }
    }

    async fn bounds(&self, stream: Stream) -> Result<Range<Offset>, LogError> {
        Ok(self.with(stream, |s| s.first..s.end()))
    }

    async fn register(
        &self,
        stream: Stream,
        consumer: Consumer,
        start: Start,
    ) -> Result<Position, LogError> {
        self.with(stream, |s| {
            if let Ok(position) = s.position(consumer) {
                return Ok(position);
            }
            let position = s.start(start)?;
            s.consumers.insert(consumer, position);
            Ok(position)
        })
    }

    async fn reset(
        &self,
        stream: Stream,
        consumer: Consumer,
        start: Start,
    ) -> Result<Position, LogError> {
        self.with(stream, |s| {
            s.position(consumer)?;
            let position = s.start(start)?;
            s.consumers.insert(consumer, position);
            s.delete_passed();
            Ok(position)
        })
    }

    async fn unregister(&self, stream: Stream, consumer: Consumer) -> Result<(), LogError> {
        self.with(stream, |s| {
            s.consumers.remove(&consumer);
            s.delete_passed();
        });
        Ok(())
    }

    async fn position(&self, stream: Stream, consumer: Consumer) -> Result<Position, LogError> {
        self.with(stream, |s| s.position(consumer))
    }

    async fn prepare(
        &self,
        stream: Stream,
        consumer: Consumer,
        requested: Offset,
    ) -> Result<String, LogError> {
        self.with(stream, |s| {
            let (position, end) = (s.position(consumer)?, s.end());
            let other = position
                .prepared
                .is_some_and(|prepared| prepared != requested);
            if other || requested <= position.committed || requested > end {
                return Err(LogError::InvalidPosition {
                    requested,
                    position,
                    end,
                });
            }
            if position.prepared.is_some() {
                return Ok(s.tokens[&consumer].clone());
            }
            let range = format!("{}-{requested}", position.committed);
            let token = format!("{}:{}:{}:{range}", self.id, stream.name(), consumer.name());
            s.tokens.insert(consumer, token.clone());
            let prepared = Some(requested);
            s.consumers.insert(
                consumer,
                Position {
                    prepared,
                    ..position
                },
            );
            Ok(token)
        })
    }

    async fn commit(
        &self,
        stream: Stream,
        consumer: Consumer,
        requested: Offset,
    ) -> Result<(), LogError> {
        self.with(stream, |s| {
            let (position, end) = (s.position(consumer)?, s.end());
            let other = position
                .prepared
                .is_some_and(|prepared| prepared != requested);
            if other || requested < position.committed || requested > end {
                return Err(LogError::InvalidPosition {
                    requested,
                    position,
                    end,
                });
            }
            let done = Position {
                committed: requested,
                prepared: None,
            };
            s.consumers.insert(consumer, done);
            s.delete_passed();
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::check_log_contract;

    #[tokio::test]
    async fn meets_the_contract() {
        let log = MemoryLog::default();
        check_log_contract(async || Ok(log.clone())).await;
    }

    #[tokio::test]
    async fn shows_lost_records_and_a_full_log() {
        let log = MemoryLog::default();
        let records = vec![Bytes::from("a"), Bytes::from("b")];
        log.append(Stream::Events, records.clone()).await.unwrap();
        log.lose(Stream::Events, 0);
        let batch = log.read(Stream::Events, 0, None, 1000).await.unwrap();
        assert!(matches!(&batch.entries[0], Entry::Lost { offsets, .. } if *offsets == (0..1)));
        assert!(matches!(&batch.entries[1], Entry::Record(r) if r.offset == 1));
        log.set_full(true);
        let full = log.append(Stream::Events, records).await;
        assert!(matches!(full, Err(LogError::Full)));
    }

    /// Two processes must not make the same ids, so a counter is not enough.
    #[test]
    fn ids_are_random() {
        let ids = [(); 2].map(|()| MemoryLog::default().log_id().to_owned());
        assert_ne!(ids[0], ids[1]);
        for id in ids {
            let uuid = Uuid::parse_str(id.strip_prefix("memory-").unwrap()).unwrap();
            assert_eq!(uuid.get_version_num(), 4);
        }
    }

    #[tokio::test]
    async fn a_prepared_batch_keeps_its_token() {
        let log = MemoryLog::default();
        let (stream, consumer) = (Stream::Events, Consumer::Ingest);
        log.append(stream, vec![Bytes::new(); 3]).await.unwrap();
        log.register(stream, consumer, Start::Oldest).await.unwrap();
        let old = log.prepare(stream, consumer, 2).await.unwrap();
        assert_eq!(old, format!("{}:events:ingest:0-2", log.log_id()));
        let restored = log.with_new_id();
        assert_ne!(restored.log_id(), log.log_id());
        assert_eq!(restored.prepare(stream, consumer, 2).await.unwrap(), old);
        restored.commit(stream, consumer, 2).await.unwrap();
        let new = restored.prepare(stream, consumer, 3).await.unwrap();
        assert_eq!(new, format!("{}:events:ingest:2-3", restored.log_id()));
    }

    /// Runs the check on a log that `damage` breaks each time it is opened.
    async fn is_rejected(damage: fn(&mut State)) -> bool {
        let log = MemoryLog::default();
        let check = async move {
            check_log_contract(async || {
                damage(&mut log.state.lock().unwrap());
                Ok(log.clone())
            })
            .await;
        };
        let local = tokio::task::LocalSet::new();
        let result = local
            .run_until(async { tokio::task::spawn_local(check).await })
            .await;
        result.is_err_and(|error| error.is_panic())
    }

    #[tokio::test]
    async fn the_check_rejects_broken_logs() {
        assert!(!is_rejected(|_| {}).await);
        let acknowledges_before_storing: fn(&mut State) = |state| {
            for stream in state.streams.values_mut() {
                stream.records.pop_back();
            }
        };
        assert!(is_rejected(acknowledges_before_storing).await);
        let reuses_offsets: fn(&mut State) = |state| {
            for stream in state.streams.values_mut().filter(|s| s.records.is_empty()) {
                stream.first = 0;
            }
        };
        assert!(is_rejected(reuses_offsets).await);
        let forgets_prepared_batches: fn(&mut State) = |state| {
            let streams = state.streams.values_mut();
            for position in streams.flat_map(|s| s.consumers.values_mut()) {
                position.prepared = None;
            }
        };
        assert!(is_rejected(forgets_prepared_batches).await);
        let changes_tokens: fn(&mut State) = |state| {
            let streams = state.streams.values_mut();
            for token in streams.flat_map(|s| s.tokens.values_mut()) {
                token.push('x');
            }
        };
        assert!(is_rejected(changes_tokens).await);
        let forgets_the_last_commit: fn(&mut State) = |state| {
            let streams = state.streams.values_mut();
            let mut positions = streams.flat_map(|s| s.consumers.values_mut());
            if let Some(position) = positions.find(|p| p.committed == 3) {
                position.committed = 2;
            }
        };
        assert!(is_rejected(forgets_the_last_commit).await);
        assert!(is_rejected(|state| state.interleave = true).await);
    }
}
