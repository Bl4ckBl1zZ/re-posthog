//! Logs for the tests. The real one is in another crate.

use std::fs;
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};

use app_core::log::{Batch, Consumer, DurableLog, LogError, Offset, Position, Start, Stream};
use app_core::testing::MemoryLog;
use async_trait::async_trait;
use bytes::Bytes;

/// [`MemoryLog`] with an id that no other test process has. Otherwise ClickHouse takes
/// the rows of one test for those of another. For [`Stream::Replay`] and
/// [`Consumer::Ingest`], it can also be on disk, for tests that kill the process.
pub struct TestLog {
    directory: Option<PathBuf>,
    id: String,
    memory: MemoryLog,
}

impl TestLog {
    pub fn in_memory(memory: MemoryLog) -> Self {
        Self {
            directory: None,
            id: uuid::Uuid::new_v4().to_string(),
            memory,
        }
    }

    pub async fn create(directory: &Path, records: Vec<Bytes>) {
        fs::write(directory.join("id"), uuid::Uuid::new_v4().to_string()).unwrap();
        let mut file = fs::File::create_new(directory.join("records")).unwrap();
        for record in records {
            file.write_all(&(record.len() as u32).to_le_bytes())
                .unwrap();
            file.write_all(&record).unwrap();
        }
        file.sync_all().unwrap();
    }

    pub async fn open(directory: &Path) -> Self {
        let data = Bytes::from(fs::read(directory.join("records")).unwrap());
        let (mut records, mut at) = (vec![], 0);
        while at < data.len() {
            let length = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
            records.push(data.slice(at + 4..at + 4 + length));
            at += 4 + length;
        }
        let memory = MemoryLog::default();
        memory.append(Stream::Replay, records).await.unwrap();
        if let Ok(position) = fs::read_to_string(directory.join("position")) {
            let mut parts = position.split(' ').map(|part| part.parse::<Offset>().ok());
            let (committed, prepared) = (parts.next().flatten().unwrap(), parts.next().flatten());
            let (stream, consumer) = (Stream::Replay, Consumer::Ingest);
            memory
                .register(stream, consumer, Start::Oldest)
                .await
                .unwrap();
            memory.commit(stream, consumer, committed).await.unwrap();
            if let Some(end) = prepared {
                memory.prepare(stream, consumer, end).await.unwrap();
            }
        }
        Self {
            directory: Some(directory.into()),
            id: fs::read_to_string(directory.join("id")).unwrap(),
            memory,
        }
    }

    async fn save(&self, stream: Stream, consumer: Consumer) -> Result<(), LogError> {
        let Some(directory) = &self.directory else {
            return Ok(());
        };
        let position = self.memory.position(stream, consumer).await?;
        let prepared = position.prepared.map_or("-".into(), |end| end.to_string());
        let new = directory.join("position.new");
        let mut file = fs::File::create(&new)?;
        write!(file, "{} {prepared}", position.committed)?;
        file.sync_all()?;
        fs::rename(new, directory.join("position"))?;
        Ok(())
    }
}

#[async_trait]
impl DurableLog for TestLog {
    fn log_id(&self) -> &str {
        &self.id
    }

    async fn append(&self, stream: Stream, records: Vec<Bytes>) -> Result<Offset, LogError> {
        if self.directory.is_some() {
            return Err(LogError::Unavailable("only made with `create`".into()));
        }
        self.memory.append(stream, records).await
    }

    async fn read(
        &self,
        stream: Stream,
        from: Offset,
        until: Option<Offset>,
        max_bytes: usize,
    ) -> Result<Batch, LogError> {
        self.memory.read(stream, from, until, max_bytes).await
    }

    async fn wait_for(&self, stream: Stream, offset: Offset) -> Result<(), LogError> {
        self.memory.wait_for(stream, offset).await
    }

    async fn bounds(&self, stream: Stream) -> Result<Range<Offset>, LogError> {
        self.memory.bounds(stream).await
    }

    async fn register(
        &self,
        stream: Stream,
        consumer: Consumer,
        start: Start,
    ) -> Result<Position, LogError> {
        let position = self.memory.register(stream, consumer, start).await?;
        self.save(stream, consumer).await?;
        Ok(position)
    }

    async fn unregister(&self, stream: Stream, consumer: Consumer) -> Result<(), LogError> {
        self.memory.unregister(stream, consumer).await
    }

    async fn reset(
        &self,
        stream: Stream,
        consumer: Consumer,
        start: Start,
    ) -> Result<Position, LogError> {
        self.memory.reset(stream, consumer, start).await
    }

    async fn position(&self, stream: Stream, consumer: Consumer) -> Result<Position, LogError> {
        self.memory.position(stream, consumer).await
    }

    async fn prepare(
        &self,
        stream: Stream,
        consumer: Consumer,
        end: Offset,
    ) -> Result<String, LogError> {
        let start = self.position(stream, consumer).await?.committed;
        self.memory.prepare(stream, consumer, end).await?;
        self.save(stream, consumer).await?;
        let (id, stream, consumer) = (&self.id, stream.name(), consumer.name());
        Ok(format!("{id}:{stream}:{consumer}:{start}-{end}"))
    }

    async fn commit(
        &self,
        stream: Stream,
        consumer: Consumer,
        next: Offset,
    ) -> Result<(), LogError> {
        self.memory.commit(stream, consumer, next).await?;
        self.save(stream, consumer).await
    }
}
