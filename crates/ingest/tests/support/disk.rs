//! A log and a person store that survive the death of the process. Simple and slow.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId};
use app_core::log::{
    Batch, Consumer, DurableLog, Entry, LogError, Offset, Position, RECORD_OVERHEAD, Record, Start,
    Stream,
};
use app_core::persons::{
    GroupChange, ImportReport, ImportedPerson, Merge, MergeKind, Person, PersonChange,
    PersonResult, PersonStore, Properties, Unread,
};
use app_core::testing::{MemoryLog, MemoryPersons};
use async_trait::async_trait;
use bytes::Bytes;
use serde_json::{Value, json};

/// Only the events stream, with records that were written before.
pub struct DiskLog {
    directory: PathBuf,
    records: Vec<Bytes>,
}

impl DiskLog {
    pub fn create(directory: &Path, records: &[Bytes]) {
        std::fs::create_dir_all(directory).unwrap();
        let mut data = vec![];
        for record in records {
            data.extend((record.len() as u32).to_le_bytes());
            data.extend(record);
        }
        std::fs::write(directory.join("records"), data).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        std::fs::write(directory.join("id-of-the-log"), id).unwrap();
    }

    pub fn open(directory: &Path) -> (Self, String) {
        let data = std::fs::read(directory.join("records")).unwrap();
        let mut records = vec![];
        let mut rest = &data[..];
        while let Some((length, after)) = rest.split_first_chunk::<4>() {
            let (record, after) = after.split_at(u32::from_le_bytes(*length) as usize);
            records.push(Bytes::copy_from_slice(record));
            rest = after;
        }
        let id = std::fs::read_to_string(directory.join("id-of-the-log")).unwrap();
        let directory = directory.to_owned();
        (Self { directory, records }, id)
    }

    fn path(&self, consumer: Consumer) -> PathBuf {
        self.directory.join(format!("position-{}", consumer.name()))
    }

    fn write(&self, consumer: Consumer, position: Position) -> Result<(), LogError> {
        let json = json!([position.committed, position.prepared]).to_string();
        let new = self.directory.join("position-new");
        std::fs::write(&new, json)?;
        Ok(std::fs::rename(new, self.path(consumer))?)
    }
}

/// With its id, which the trait returns as a reference.
pub struct OpenLog(pub DiskLog, pub String);

#[async_trait]
impl DurableLog for OpenLog {
    fn log_id(&self) -> &str {
        &self.1
    }

    async fn append(&self, _: Stream, _: Vec<Bytes>) -> Result<Offset, LogError> {
        Err(LogError::Full)
    }

    async fn read(
        &self,
        _: Stream,
        from: Offset,
        until: Option<Offset>,
        max_bytes: usize,
    ) -> Result<Batch, LogError> {
        let end = until
            .unwrap_or(Offset::MAX)
            .min(self.0.records.len() as Offset);
        let mut batch = Batch {
            entries: vec![],
            next: from,
        };
        let mut size = 0;
        while batch.next < end {
            let payload = self.0.records[batch.next as usize].clone();
            size += payload.len() + RECORD_OVERHEAD;
            if size > max_bytes && !batch.entries.is_empty() {
                break;
            }
            let offset = batch.next;
            batch
                .entries
                .push(Entry::Record(Record { offset, payload }));
            batch.next += 1;
        }
        Ok(batch)
    }

    async fn wait_for(&self, stream: Stream, offset: Offset) -> Result<(), LogError> {
        if self.bounds(stream).await?.contains(&offset) {
            return Ok(());
        }
        std::future::pending().await
    }

    async fn bounds(&self, stream: Stream) -> Result<Range<Offset>, LogError> {
        let end = if stream == Stream::Events {
            self.0.records.len()
        } else {
            0
        };
        Ok(0..end as Offset)
    }

    async fn register(
        &self,
        stream: Stream,
        consumer: Consumer,
        _: Start,
    ) -> Result<Position, LogError> {
        if let Ok(position) = self.position(stream, consumer).await {
            return Ok(position);
        }
        let position = Position {
            committed: 0,
            prepared: None,
        };
        self.0.write(consumer, position)?;
        Ok(position)
    }

    async fn unregister(&self, _: Stream, consumer: Consumer) -> Result<(), LogError> {
        Ok(std::fs::remove_file(self.0.path(consumer))?)
    }

    async fn reset(&self, _: Stream, _: Consumer, _: Start) -> Result<Position, LogError> {
        unimplemented!()
    }

    async fn position(&self, _: Stream, consumer: Consumer) -> Result<Position, LogError> {
        let json = std::fs::read(self.0.path(consumer)).map_err(|_| LogError::NotRegistered)?;
        let (committed, prepared) = serde_json::from_slice(&json).unwrap();
        Ok(Position {
            committed,
            prepared,
        })
    }

    async fn prepare(
        &self,
        s: Stream,
        consumer: Consumer,
        end: Offset,
    ) -> Result<String, LogError> {
        let position = self.position(s, consumer).await?;
        assert!(end > position.committed && position.prepared.is_none_or(|p| p == end));
        let prepared = Some(end);
        self.0.write(
            consumer,
            Position {
                prepared,
                ..position
            },
        )?;
        let (id, start) = (self.log_id(), position.committed);
        Ok(format!(
            "{id}:{}:{}:{start}-{end}",
            s.name(),
            consumer.name()
        ))
    }

    async fn commit(&self, s: Stream, consumer: Consumer, next: Offset) -> Result<(), LogError> {
        let position = self.position(s, consumer).await?;
        assert!(position.prepared.is_none_or(|p| p == next));
        self.0.write(
            consumer,
            Position {
                committed: next,
                prepared: None,
            },
        )
    }
}

/// The log of the fakes, whose ids start again in each process. Tests run in many
/// processes with one ClickHouse, which would take their batches for repeats.
#[derive(Clone)]
pub struct NamedLog {
    pub log: MemoryLog,
    id: std::sync::Arc<str>,
    /// Commits never end while it is set.
    pub holds_commits: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// How many of those there were.
    pub held: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Default for NamedLog {
    fn default() -> Self {
        Self {
            log: MemoryLog::default(),
            id: uuid::Uuid::new_v4().to_string().into(),
            holds_commits: std::sync::Arc::default(),
            held: std::sync::Arc::default(),
        }
    }
}

#[async_trait]
impl DurableLog for NamedLog {
    fn log_id(&self) -> &str {
        &self.id
    }

    async fn append(&self, s: Stream, records: Vec<Bytes>) -> Result<Offset, LogError> {
        self.log.append(s, records).await
    }

    async fn read(
        &self,
        s: Stream,
        from: Offset,
        until: Option<Offset>,
        max_bytes: usize,
    ) -> Result<Batch, LogError> {
        let mut batch = self.log.read(s, from, until, max_bytes).await?;
        // The log on disk reports neighbours that are lost as one entry.
        batch.entries.dedup_by(|next, before| match (before, next) {
            (
                Entry::Lost {
                    offsets: before, ..
                },
                Entry::Lost { offsets: next, .. },
            ) => {
                before.end = next.end;
                true
            }
            _ => false,
        });
        Ok(batch)
    }

    async fn wait_for(&self, s: Stream, offset: Offset) -> Result<(), LogError> {
        self.log.wait_for(s, offset).await
    }

    async fn bounds(&self, s: Stream) -> Result<Range<Offset>, LogError> {
        self.log.bounds(s).await
    }

    async fn register(&self, s: Stream, c: Consumer, start: Start) -> Result<Position, LogError> {
        self.log.register(s, c, start).await
    }

    async fn unregister(&self, s: Stream, c: Consumer) -> Result<(), LogError> {
        self.log.unregister(s, c).await
    }

    async fn reset(&self, s: Stream, c: Consumer, start: Start) -> Result<Position, LogError> {
        self.log.reset(s, c, start).await
    }

    async fn position(&self, s: Stream, c: Consumer) -> Result<Position, LogError> {
        self.log.position(s, c).await
    }

    async fn prepare(&self, s: Stream, c: Consumer, end: Offset) -> Result<String, LogError> {
        let start = self.log.position(s, c).await?.committed;
        self.log.prepare(s, c, end).await?;
        let (id, stream, consumer) = (&self.id, s.name(), c.name());
        Ok(format!("{id}:{stream}:{consumer}:{start}-{end}"))
    }

    async fn commit(&self, s: Stream, c: Consumer, next: Offset) -> Result<(), LogError> {
        if self.holds_commits.load(std::sync::atomic::Ordering::SeqCst) {
            self.held.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::future::pending::<()>().await;
        }
        self.log.commit(s, c, next).await
    }
}

/// Writes each change to a file first and makes its state from the file at the start.
/// It panics if a batch is applied again with other changes, which would mean that
/// the batch was not rebuilt as it was.
pub struct DiskPersons {
    /// A batch can come again with fewer changes, for events that are known to be stored.
    pub allows_fewer: std::sync::atomic::AtomicBool,
    memory: MemoryPersons,
    state: Mutex<State>,
}

struct State {
    file: File,
    applied: HashMap<(i64, String), Vec<PersonChange>>,
}

impl DiskPersons {
    pub async fn open(path: &Path) -> Self {
        let memory = MemoryPersons::default();
        let mut applied = HashMap::new();
        let text = std::fs::read_to_string(path).unwrap_or_default();
        // A last line that was cut off never took effect. Only the rest is cut, since
        // this process can be killed here as well.
        let whole = text.rfind('\n').map_or("", |end| &text[..=end]);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .unwrap();
        file.set_len(whole.len() as u64).unwrap();
        for line in whole.lines() {
            let line: Value = serde_json::from_str(line).unwrap();
            if let Some(kind) = line["group_type"].as_str() {
                let project = ProjectId(line["project"].as_i64().unwrap());
                memory.group_index(project, kind).await.unwrap();
                continue;
            }
            let team = line["team"].as_i64().unwrap();
            let batch = line["batch"].as_str().unwrap().to_owned();
            let changes: Vec<_> = line["changes"]
                .as_array()
                .unwrap()
                .iter()
                .map(read)
                .collect();
            memory
                .apply(TeamId(team), &batch, changes.clone())
                .await
                .unwrap();
            let again = applied.insert((team, batch), changes);
            assert!(again.is_none(), "a batch was applied twice");
        }
        let file = OpenOptions::new().append(true).open(path).unwrap();
        Self {
            allows_fewer: false.into(),
            memory,
            state: Mutex::new(State { file, applied }),
        }
    }

    /// Number of calls that changed something.
    pub fn batches(&self) -> usize {
        self.state.lock().unwrap().applied.len()
    }

    pub fn changes(&self) -> usize {
        let state = self.state.lock().unwrap();
        state.applied.values().map(Vec::len).sum()
    }
}

fn write(change: &PersonChange) -> Value {
    let merge = change.merge.as_ref();
    json!({
        "distinct_id": change.distinct_id, "uuid": change.event_uuid, "time": change.timestamp,
        "process": change.process, "identify": change.identify,
        "always": change.force,
        "source": merge.map(|merge| &merge.source),
        "force": merge.is_some_and(|merge| merge.kind == MergeKind::Force),
        "set": change.set, "set_once": change.set_once, "unset": change.unset,
        "unread": change.unread.as_ref().map(|unread| (&unread.set, &unread.set_once, &unread.unset)),
    })
}

fn read(json: &Value) -> PersonChange {
    let get = |key: &str| json[key].clone();
    let kind = if json["force"] == true {
        MergeKind::Force
    } else {
        MergeKind::Safe
    };
    PersonChange {
        distinct_id: serde_json::from_value(get("distinct_id")).unwrap(),
        event_uuid: serde_json::from_value(get("uuid")).unwrap(),
        timestamp: serde_json::from_value(get("time")).unwrap(),
        process: json["process"] == true,
        identify: json["identify"] == true,
        force: json["always"] == true,
        merge: json["source"].as_str().map(|source| Merge {
            source: source.into(),
            kind,
        }),
        set: serde_json::from_value(get("set")).unwrap(),
        set_once: serde_json::from_value(get("set_once")).unwrap(),
        unset: serde_json::from_value(get("unset")).unwrap(),
        unread: serde_json::from_value::<Option<(String, String, String)>>(get("unread"))
            .unwrap()
            .map(|(set, set_once, unset)| Unread {
                set,
                set_once,
                unset,
            }),
    }
}

#[async_trait]
impl PersonStore for DiskPersons {
    async fn apply(
        &self,
        team: TeamId,
        batch: &str,
        changes: Vec<PersonChange>,
    ) -> Result<Vec<PersonResult>, ApiError> {
        // Points at which the caller can die: before it happened, and after.
        tokio::task::yield_now().await;
        {
            let mut state = self.state.lock().unwrap();
            let key = (team.0, batch.to_owned());
            if let Some(before) = state.applied.get(&key) {
                let is_fewer = self.allows_fewer.load(std::sync::atomic::Ordering::SeqCst)
                    && changes.iter().all(|change| before.contains(change));
                assert!(
                    is_fewer || *before == changes,
                    "the batch was not rebuilt as it was"
                );
            } else {
                let list: Vec<_> = changes.iter().map(write).collect();
                let line = json!({"team": team, "batch": batch, "changes": list});
                state
                    .file
                    .write_all(format!("{line}\n").as_bytes())
                    .unwrap();
                state.applied.insert(key, changes.clone());
            }
        }
        let results = self.memory.apply(team, batch, changes).await?;
        tokio::task::yield_now().await;
        Ok(results)
    }

    async fn import(&self, _: TeamId, _: Vec<ImportedPerson>) -> Result<ImportReport, ApiError> {
        unimplemented!()
    }

    async fn apply_groups(&self, team: TeamId, changes: Vec<GroupChange>) -> Result<(), ApiError> {
        tokio::task::yield_now().await;
        self.memory.apply_groups(team, changes).await
    }

    async fn group_index(&self, project: ProjectId, kind: &str) -> Result<Option<u8>, ApiError> {
        let line = json!({"project": project, "group_type": kind});
        let index = self.memory.group_index(project, kind).await?;
        let mut state = self.state.lock().unwrap();
        state
            .file
            .write_all(format!("{line}\n").as_bytes())
            .unwrap();
        Ok(index)
    }

    async fn group_types(&self, project: ProjectId) -> Result<Vec<(String, u8)>, ApiError> {
        self.memory.group_types(project).await
    }

    async fn person(&self, team: TeamId, distinct_id: &str) -> Result<Option<Person>, ApiError> {
        self.memory.person(team, distinct_id).await
    }

    async fn group_properties(
        &self,
        team: TeamId,
        type_index: u8,
        key: &str,
    ) -> Result<Option<Properties>, ApiError> {
        self.memory.group_properties(team, type_index, key).await
    }
}
