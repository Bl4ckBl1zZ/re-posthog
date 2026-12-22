//! Events of projects that keep failing, set aside on disk.
//!
//! The log is finished in order, so one project whose lookup or whose persons keep
//! failing would hold up all others. Its events move from the log to files here before
//! the log may forget them, and are worked off once it works again. While a project has
//! files, its new events come here as well, so that they stay in order.

use std::collections::HashMap;
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

use app_core::log::{Offset, Record};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use siphasher::sip::SipHasher24;

use crate::files::{self, sync};
use crate::metrics::COUNTERS;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Header {
    /// The API token of the project.
    token: String,
    /// Name of the batch that these events are when they are worked off.
    batch: String,
    /// Name of the batch of the log that they come from. The call for the persons may
    /// have worked before the project was given up, so it is repeated with this one.
    log_batch: String,
    /// Offset and length of each record. The records follow the header.
    records: Vec<(Offset, usize)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    path: PathBuf,
    pub token: String,
    pub batch: String,
    pub log_batch: String,
    pub first: Offset,
    pub count: u64,
    bytes: u64,
}

/// What a file is called when it cannot be read.
const DAMAGED: &str = "damaged";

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
                    match path.extension().and_then(|extension| extension.to_str()) {
                        // Cut off by a crash. The log still has its events.
                        Some(files::NEW) => {
                            std::fs::remove_file(&path)?;
                            continue;
                        }
                        Some(_) => continue,
                        None => {}
                    }
                    match read(&path)? {
                        Some((token, file, _)) => files.entry(token).or_default().push(file),
                        None => move_aside(&path)?,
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
        let name = format!("{batch}/parked-{:016x}", hash(token.as_bytes()));
        if self.named(&name).is_some() {
            return Ok(());
        }
        let header = Header {
            token: token.into(),
            batch: name.clone(),
            log_batch: batch.into(),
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

        let path = self
            .directory
            .join(format!("{:016x}", hash(name.as_bytes())));
        files::write(&path, &[&hash(&content).to_le_bytes(), &content])?;
        let files = self.files.entry(token.into()).or_default();
        files.push(File {
            path,
            token: token.into(),
            batch: name,
            log_batch: batch.into(),
            first: *first,
            count: records.len() as u64,
            bytes: content.len() as u64,
        });
        self.count();
        Ok(())
    }

    /// The error `InvalidData` or `NotFound` means that trying again does not help.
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
        self.forget(file);
        Ok(())
    }

    /// Keeps a file that cannot be read under another name, for somebody to repair it,
    /// so that the project goes on without it.
    pub fn move_aside(&mut self, file: &File) -> std::io::Result<()> {
        move_aside(&file.path)?;
        self.forget(file);
        Ok(())
    }

    fn forget(&mut self, file: &File) {
        for files in self.files.values_mut() {
            files.retain(|other| other != file);
        }
        self.files.retain(|_, files| !files.is_empty());
        self.count();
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
        token: header.token.clone(),
        batch: header.batch,
        log_batch: header.log_batch,
        first: records.first()?.offset,
        count: records.len() as u64,
        bytes: content.len() as u64,
    };
    Some((header.token, file, records))
}

fn move_aside(path: &Path) -> std::io::Result<()> {
    tracing::error!(?path, "a file of parked events is damaged");
    match std::fs::rename(path, path.with_extension(DAMAGED)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    COUNTERS.parked_files_damaged.fetch_add(1, Relaxed);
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
            assert!(file.batch.starts_with(&file.log_batch));
            parked.remove(&file).unwrap();
        }
        assert_eq!(offsets, [3, 12, 14]);
        assert!(!parked.has("a") && parked.has("b"));
        assert!(path.join("damaged.damaged").exists() && !path.join("cut.new").exists());
    }
}
