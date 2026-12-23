use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};

use app_core::log::{Batch, Consumer, DurableLog, LogError, Offset, Position, Start, Stream};
use app_core::testing::MemoryLog;
use async_trait::async_trait;
use bytes::Bytes;
use tokio::sync::Semaphore;

type Refuse = fn(Stream, &[Bytes]) -> Option<LogError>;

/// A log in memory that can fail, wait and count.
pub struct TestLog {
    pub inner: MemoryLog,
    refuse: Refuse,
    /// An append waits for a permit before it does anything.
    pub gate: Semaphore,
    pub appends: AtomicUsize,
}

impl Default for TestLog {
    fn default() -> Self {
        Self::refusing(|_, _| None)
    }
}

impl TestLog {
    pub fn refusing(refuse: Refuse) -> Self {
        Self {
            inner: MemoryLog::default(),
            refuse,
            gate: Semaphore::new(1_000_000),
            appends: AtomicUsize::new(0),
        }
    }

    pub fn closed() -> Self {
        Self {
            gate: Semaphore::new(0),
            ..Self::default()
        }
    }
}

#[async_trait]
impl DurableLog for TestLog {
    fn log_id(&self) -> &str {
        self.inner.log_id()
    }

    async fn append(&self, stream: Stream, records: Vec<Bytes>) -> Result<Offset, LogError> {
        self.appends.fetch_add(1, Ordering::SeqCst);
        self.gate.acquire().await.unwrap().forget();
        match (self.refuse)(stream, &records) {
            Some(error) => Err(error),
            None => self.inner.append(stream, records).await,
        }
    }

    async fn read(
        &self,
        stream: Stream,
        from: Offset,
        until: Option<Offset>,
        max_bytes: usize,
    ) -> Result<Batch, LogError> {
        self.inner.read(stream, from, until, max_bytes).await
    }

    async fn wait_for(&self, stream: Stream, offset: Offset) -> Result<(), LogError> {
        self.inner.wait_for(stream, offset).await
    }

    async fn bounds(&self, stream: Stream) -> Result<Range<Offset>, LogError> {
        self.inner.bounds(stream).await
    }

    async fn register(&self, s: Stream, c: Consumer, start: Start) -> Result<Position, LogError> {
        self.inner.register(s, c, start).await
    }

    async fn unregister(&self, stream: Stream, consumer: Consumer) -> Result<(), LogError> {
        self.inner.unregister(stream, consumer).await
    }

    async fn reset(&self, s: Stream, c: Consumer, start: Start) -> Result<Position, LogError> {
        self.inner.reset(s, c, start).await
    }

    async fn position(&self, stream: Stream, consumer: Consumer) -> Result<Position, LogError> {
        self.inner.position(stream, consumer).await
    }

    async fn prepare(&self, s: Stream, c: Consumer, end: Offset) -> Result<String, LogError> {
        self.inner.prepare(s, c, end).await
    }

    async fn commit(&self, s: Stream, c: Consumer, next: Offset) -> Result<(), LogError> {
        self.inner.commit(s, c, next).await
    }
}
