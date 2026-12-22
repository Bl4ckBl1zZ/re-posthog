//! Events of projects that cannot be looked up, set aside on disk.
//!
//! The log is finished in order, so one project whose lookup keeps failing would hold
//! up all others. Its events move from the log to files here before the log may forget
//! them, and are worked off once the lookup answers. While a project has files, its new
//! events come here as well, so that they stay in order.

use std::collections::HashMap;
use std::hash::Hasher;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

use app_core::log::{Offset, Record};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use siphasher::sip::SipHasher24;

use crate::metrics::COUNTERS;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Header {
    /// The API token of the project.
    token: String,
    /// Name of the batch that these events are when they are worked off.
    batch: String,
    /// Offset and length of each record. The records follow the header.
    records: Vec<(Offset, usize)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    path: PathBuf,
    pub batch: String,
    pub first: Offset,
    count: u64,
    bytes: u64,
}

pub struct Parked {
    directory: PathBuf,
    /// By API token, the oldest first.
    files: HashMap<String, Vec<File>>,
}

impl Parked {
    pub fn open(directory: PathBuf) -> std::io::Result<Self> {
        let mut files: HashMap<String, Vec<File>> = HashMap::new();
        match std::fs::read_dir(&directory) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
            Ok(entries) => {
                for entry in entries {
                    let path = entry?.path();
                    if path.extension().is_some_and(|extension| extension == "new") {
                        // Cut off by a crash. The log still has its events.
                        std::fs::remove_file(&path)?;
                        continue;
                    }
                    match read(&path)? {
                        Some((token, file, _)) => files.entry(token).or_default().push(file),
                        None => tracing::error!(?path, "damaged file of parked events, kept"),
                    }
                }
            }
        }
        for files in files.values_mut() {
            files.sort_by_key(|file| file.first);
        }
        let parked = Self { directory, files };
        parked.count();
        Ok(parked)
    }

    pub fn has(&self, token: &str) -> bool {
        self.files.contains_key(token)
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn tokens(&self) -> Vec<String> {
        self.files.keys().cloned().collect()
    }

    pub fn bytes(&self) -> u64 {
        self.files.values().flatten().map(|file| file.bytes).sum()
    }

    pub fn first(&self, token: &str) -> Option<&File> {
        self.files.get(token)?.first()
    }

    /// Files whose records begin at this offset of the log or later.
    pub fn since(&self, offset: Offset) -> Vec<File> {
        let files = self.files.values().flatten();
        files.filter(|file| file.first >= offset).cloned().collect()
    }

    pub fn named(&self, batch: &str) -> Option<&File> {
        self.files
            .values()
            .flatten()
            .find(|file| file.batch == batch)
    }

    /// Returns once the records are durable. Doing it again changes nothing.
    pub fn add(
        &mut self,
        token: &str,
        batch: &str,
        records: &[(Offset, Bytes)],
    ) -> std::io::Result<()> {
        let Some((first, _)) = records.first() else {
            return Ok(());
        };
        let batch = format!("{batch}/parked-{:016x}", hash(token.as_bytes()));
        if self.named(&batch).is_some() {
            return Ok(());
        }
        let header = Header {
            token: token.into(),
            batch: batch.clone(),
            records: records
                .iter()
                .map(|(offset, record)| (*offset, record.len()))
                .collect(),
        };
        let mut content = serde_json::to_vec(&header)?;
        content.push(b'\n');
        records
            .iter()
            .for_each(|(_, record)| content.extend(&**record));

        std::fs::create_dir_all(&self.directory)?;
        let path = self
            .directory
            .join(format!("{:016x}", hash(batch.as_bytes())));
        let new = path.with_extension("new");
        let mut file = std::fs::File::create(&new)?;
        file.write_all(&hash(&content).to_le_bytes())?;
        file.write_all(&content)?;
        file.sync_all()?;
        std::fs::rename(&new, &path)?;
        sync(&self.directory)?;
        if let Some(parent) = self.directory.parent() {
            sync(parent)?;
        }
        let files = self.files.entry(token.into()).or_default();
        files.push(File {
            path,
            batch,
            first: *first,
            count: records.len() as u64,
            bytes: content.len() as u64,
        });
        self.count();
        Ok(())
    }

    pub fn records(file: &File) -> std::io::Result<Vec<Record>> {
        let read = read(&file.path)?;
        let (_, _, records) = read.ok_or(std::io::ErrorKind::InvalidData)?;
        Ok(records)
    }

    /// Only when everything about its events is stored.
    pub fn remove(&mut self, file: &File) -> std::io::Result<()> {
        match std::fs::remove_file(&file.path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => sync(&self.directory)?,
        }
        for files in self.files.values_mut() {
            files.retain(|other| other != file);
        }
        self.files.retain(|_, files| !files.is_empty());
        self.count();
        Ok(())
    }

    fn count(&self) {
        let events = self.files.values().flatten().map(|file| file.count).sum();
        COUNTERS.events_parked.store(events, Relaxed);
    }
}

/// `None` if it is damaged.
fn read(path: &Path) -> std::io::Result<Option<(String, File, Vec<Record>)>> {
    let content = Bytes::from(std::fs::read(path)?);
    Ok(parse(path, &content))
}

fn parse(path: &Path, content: &Bytes) -> Option<(String, File, Vec<Record>)> {
    let sum = content.first_chunk::<8>()?;
    let content = content.slice(8..);
    if hash(&content).to_le_bytes() != *sum {
        return None;
    }
    let end = content.iter().position(|byte| *byte == b'\n')?;
    let header: Header = serde_json::from_slice(&content[..end]).ok()?;
    let mut at = end + 1;
    let mut records = vec![];
    for (offset, length) in header.records {
        let payload = content.slice(at..at + length);
        records.push(Record { offset, payload });
        at += length;
    }
    let file = File {
        path: path.to_owned(),
        batch: header.batch,
        first: records.first()?.offset,
        count: records.len() as u64,
        bytes: content.len() as u64,
    };
    Some((header.token, file, records))
}

/// Makes the names in a directory durable.
fn sync(directory: &Path) -> std::io::Result<()> {
    if cfg!(unix) {
        std::fs::File::open(directory)?.sync_all()?;
    }
    Ok(())
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hasher = SipHasher24::new();
    hasher.write(bytes);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_survive_a_restart_in_order() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("ingest/parked");
        let mut parked = Parked::open(path.clone()).unwrap();
        assert!(parked.is_empty());
        let record = |n: u64| (n, Bytes::from(format!("record\n{n}")));
        parked
            .add("a", "batch-2", &[record(12), record(14)])
            .unwrap();
        parked.add("a", "batch-1", &[record(3)]).unwrap();
        parked.add("b", "batch-1", &[record(4)]).unwrap();
        parked.add("b", "batch-1", &[record(4)]).unwrap();
        std::fs::write(path.join("cut.new"), "x").unwrap();
        std::fs::write(path.join("damaged"), "0123456789").unwrap();

        let mut parked = Parked::open(path.clone()).unwrap();
        assert!(parked.has("a") && parked.has("b") && !parked.has("c"));
        let mut offsets = vec![];
        while let Some(file) = parked.first("a").cloned() {
            let records = Parked::records(&file).unwrap();
            offsets.extend(records.iter().map(|record| record.offset));
            assert!(records.iter().all(|r| record(r.offset).1 == r.payload));
            assert_eq!(parked.named(&file.batch), Some(&file));
            parked.remove(&file).unwrap();
        }
        assert_eq!(offsets, [3, 12, 14]);
        assert!(!parked.has("a") && parked.has("b"));
        assert!(path.join("damaged").exists() && !path.join("cut.new").exists());
    }
}
