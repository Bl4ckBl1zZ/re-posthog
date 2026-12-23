//! Events of projects that keep failing, set aside on disk.
//!
//! The log is finished in order, so one project whose lookup or whose persons keep
//! failing would hold up all others. Its events move from the log to files here before
//! the log may forget them, and are worked off once it works again. While a project has
//! files, its new events come here as well, so that they stay in order.
//!
//! In a second folder, exceptions wait for their source maps. The other events of their
//! project go on meanwhile: exceptions change no person, so their order does not matter.

use std::collections::{BTreeMap, HashMap};
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

use app_core::event::{CapturedEvent, LogRecord as _};
use app_core::log::{Offset, Record};
use bytes::Bytes;
use chrono::{DateTime, Utc};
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
    /// Offset and length of each record. The records follow the header, and after them it
    /// comes once more, for a file that is damaged.
    records: Vec<(Offset, usize)>,
    /// A checksum of each record. None in files of older versions.
    #[serde(default)]
    sums: Vec<u64>,
    /// When they were set aside. Only for events that wait.
    #[serde(default)]
    since: Option<DateTime<Utc>>,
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
    pub since: Option<DateTime<Utc>>,
}

/// Why events are here. Also the name of the folder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// Their project fails.
    Parked,
    /// Their source maps are loaded.
    Waiting,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Parked => "parked",
            Self::Waiting => "waiting",
        }
    }
}

/// Where they are, in `DATA_DIR`.
pub const FOLDERS: [&str; 2] = ["ingest/parked", "ingest/waiting"];

/// How many events are set aside, by API token. Only looks, so it can run beside the server.
/// `None`: this is not the directory of a server.
pub fn set_aside(data_dir: &Path) -> std::io::Result<Option<BTreeMap<String, u64>>> {
    use std::io::ErrorKind::NotFound;
    let mut found = None;
    for folder in FOLDERS {
        let entries = match std::fs::read_dir(data_dir.join(folder)) {
            Err(error) if error.kind() == NotFound => continue,
            entries => entries?,
        };
        let found = found.get_or_insert_with(BTreeMap::new);
        for entry in entries {
            let path = entry?.path();
            // Being written, or damaged.
            if path.extension().is_some() {
                continue;
            }
            match read(&path) {
                Ok(Some((token, file, _))) => *found.entry(token).or_default() += file.count,
                Ok(None) => {}
                // Worked off in the meantime.
                Err(error) if error.kind() == NotFound => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(found)
}

/// What a file is called when it cannot be read.
pub const DAMAGED: &str = "damaged";

pub struct Parked {
    pub kind: Kind,
    directory: PathBuf,
    /// By API token, the oldest first.
    files: HashMap<String, Vec<File>>,
}

impl Parked {
    pub fn open(directory: PathBuf, kind: Kind) -> std::io::Result<Self> {
        let mut files: HashMap<String, Vec<File>> = HashMap::new();
        let mut damaged = Vec::new();
        match std::fs::read_dir(&directory) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
            Ok(entries) => {
                for entry in entries {
                    let path = entry?.path();
                    // Another way to store them needs an ending of its own: then this version
                    // leaves those files alone.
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
                        None => damaged.push(path),
                    }
                }
            }
        }
        let mut parked = Self {
            kind,
            directory,
            files,
        };
        for path in damaged {
            let saved = rescue(&path)?;
            parked.insert(saved);
        }
        for files in parked.files.values_mut() {
            files.sort_by_key(|file| file.first);
        }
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

    /// How much one token has: files and bytes.
    pub fn size_of(&self, token: &str) -> (usize, u64) {
        let files = self.files.get(token).map_or(&[][..], Vec::as_slice);
        (files.len(), files.iter().map(|file| file.bytes).sum())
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
        since: Option<DateTime<Utc>>,
    ) -> std::io::Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        let mut name = format!(
            "{batch}/{}-{:016x}",
            self.kind.name(),
            hash(token.as_bytes())
        );
        if self.kind == Kind::Waiting {
            // If the batch is decided again, others can wait than before. What is in two files
            // is stored once, because the window has it then.
            let offsets = records.iter().map(|(offset, _)| offset.to_le_bytes());
            name += &format!("-{:016x}", hash(&offsets.collect::<Vec<_>>().concat()));
        }
        if self.named(&name).is_some() {
            return Ok(());
        }
        let file = store(&self.directory, token, &name, batch, records, since)?;
        self.insert(Some(file));
        self.count();
        Ok(())
    }

    fn insert(&mut self, file: Option<File>) {
        // It can be there already, if the process ended in the middle of a rescue.
        if let Some(file) = file.filter(|file| self.named(&file.batch).is_none()) {
            let files = self.files.entry(file.token.clone()).or_default();
            files.push(file);
        }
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

    /// Replaces a file that is damaged by one with all records of it that are whole. The rest
    /// is kept under another name, for somebody to repair it, and the project goes on without
    /// it. Returns how many events that are.
    pub fn rescue(&mut self, file: &File) -> std::io::Result<u64> {
        let saved = match rescue(&file.path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            saved => saved?,
        };
        self.forget(file);
        let count = saved.as_ref().map_or(0, |file| file.count);
        self.insert(saved);
        if let Some(files) = self.files.get_mut(&file.token) {
            files.sort_by_key(|file| file.first);
        }
        self.count();
        Ok(file.count.saturating_sub(count))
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
        match self.kind {
            Kind::Parked => COUNTERS.events_parked.store(events, Relaxed),
            Kind::Waiting => {
                COUNTERS.exceptions_waiting.store(events, Relaxed);
                let since = self.files.values().flatten().filter_map(|file| file.since);
                let since = since.min().map_or(0, |since| since.timestamp());
                COUNTERS.waiting_since.store(since, Relaxed);
            }
        }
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
        since: header.since,
    };
    Some((header.token, file, records))
}

/// Returns once the file is durable.
fn store(
    directory: &Path,
    token: &str,
    batch: &str,
    log_batch: &str,
    records: &[(Offset, Bytes)],
    since: Option<DateTime<Utc>>,
) -> std::io::Result<File> {
    let header = Header {
        token: token.into(),
        batch: batch.into(),
        log_batch: log_batch.into(),
        records: records
            .iter()
            .map(|(offset, record)| (*offset, record.len()))
            .collect(),
        sums: records.iter().map(|(_, record)| hash(record)).collect(),
        since,
    };
    let mut header = serde_json::to_vec(&header)?;
    header.push(b'\n');
    let mut content = header.clone();
    for (_, record) in records {
        content.extend(&**record);
    }
    content.push(b'\n');
    content.extend(&header);

    let path = directory.join(format!("{:016x}", hash(batch.as_bytes())));
    files::write(&path, &[&hash(&content).to_le_bytes(), &content])?;
    Ok(File {
        path,
        token: token.into(),
        batch: batch.into(),
        log_batch: log_batch.into(),
        first: records.first().map_or(0, |(offset, _)| *offset),
        count: records.len() as u64,
        bytes: content.len() as u64,
        since,
    })
}

/// See [`Parked::rescue`]. Doing it again after a crash gives the same.
fn rescue(path: &Path) -> std::io::Result<Option<File>> {
    let content = Bytes::from(std::fs::read(path)?);
    let found = whole_records(&content);
    let count = found.as_ref().map_or(0, |found| found.whole.len());
    tracing::error!(?path, events = count, "a file of parked events is damaged");
    let Some(found) = found.filter(|found| !found.whole.is_empty()) else {
        // It is deleted some time after this, however old it is. If this fails, just earlier.
        let file = std::fs::File::options().write(true).open(path);
        let _ = file.and_then(|file| file.set_modified(std::time::SystemTime::now()));
        std::fs::rename(path, path.with_extension(DAMAGED))?;
        COUNTERS.parked_files_damaged.fetch_add(1, Relaxed);
        return Ok(None);
    };
    // A batch of its own: ClickHouse and the persons may know the old one, with more events.
    let Header { token, batch, .. } = &found.header;
    let batch = format!("{batch}/saved");
    let directory = path.parent().unwrap_or(Path::new("."));
    let file = store(
        directory,
        token,
        &batch,
        &batch,
        &found.whole,
        found.header.since,
    )?;
    if !found.rest.is_empty() {
        let mut header = serde_json::to_vec(&found.header)?;
        header.push(b'\n');
        files::write(&path.with_extension(DAMAGED), &[&header, &found.rest])?;
        COUNTERS.parked_files_damaged.fetch_add(1, Relaxed);
    }
    std::fs::remove_file(path)?;
    sync(directory)?;
    Ok(Some(file))
}

struct Whole {
    header: Header,
    whole: Vec<(Offset, Bytes)>,
    /// The bytes of all other records.
    rest: Vec<u8>,
}

/// What can still be read of a damaged file, with the better one of its two headers. `None`:
/// neither can be read.
fn whole_records(content: &Bytes) -> Option<Whole> {
    let content = content.get(8..).map(|_| content.slice(8..))?;
    let find = |header: Header, start: usize| {
        let (mut whole, mut rest, mut at) = (vec![], vec![], start);
        for (n, (offset, length)) in header.records.iter().enumerate() {
            let end = at.saturating_add(*length).min(content.len());
            let record = content.slice(at.min(end)..end);
            at = end;
            let is_same = header.sums.get(n).map(|sum| *sum == hash(&record));
            let is_whole = record.len() == *length
                && match CapturedEvent::decode(&record) {
                    // The header can be the damaged part, and name another project.
                    Ok(event) => event.token == header.token && is_same.unwrap_or(true),
                    // It was like that before, or is of a newer version.
                    Err(_) => is_same.unwrap_or(false),
                };
            match is_whole {
                true => whole.push((*offset, record)),
                false => rest.extend_from_slice(&record),
            }
        }
        Whole {
            header,
            whole,
            rest,
        }
    };
    let end = content.iter().position(|byte| *byte == b'\n');
    let first = end.and_then(|end| {
        let header = serde_json::from_slice(&content[..end]).ok()?;
        Some(find(header, end + 1))
    });
    let lines = content.strip_suffix(b"\n");
    let start = lines.and_then(|lines| lines.iter().rposition(|byte| *byte == b'\n'));
    let last = start.and_then(|start| {
        let header: Header = serde_json::from_slice(&content[start + 1..]).ok()?;
        let lengths = header.records.iter().map(|(_, length)| *length);
        let length = lengths.fold(0, usize::saturating_add);
        Some(find(header, start.checked_sub(length)?))
    });
    let found = [last, first].into_iter().flatten();
    found.max_by_key(|found| found.whole.len())
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hasher = SipHasher24::new();
    hasher.write(bytes);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(numbers: std::ops::Range<u64>) -> Vec<(Offset, Bytes)> {
        let at = chrono::DateTime::UNIX_EPOCH;
        let event = |n| CapturedEvent::refused("a", at, "reason", &format!("event {n}"), "text");
        numbers.map(|n| (n, event(n).encode().unwrap())).collect()
    }

    /// Damages the only file, opens it again, and returns the offsets that are left and
    /// what is kept of the others.
    fn damaged(
        records: &[(Offset, Bytes)],
        damage: impl Fn(&mut Vec<u8>),
    ) -> (Vec<Offset>, Vec<u8>) {
        let directory = tempfile::tempdir().unwrap();
        let mut parked = Parked::open(directory.path().into(), Kind::Waiting).unwrap();
        let since = Some(chrono::DateTime::UNIX_EPOCH);
        parked.add("a", "batch", records, since).unwrap();
        let file = parked.first("a").unwrap().clone();
        let mut content = std::fs::read(&file.path).unwrap();
        damage(&mut content);
        std::fs::write(&file.path, &content).unwrap();
        assert!(Parked::records(&file).is_err());

        // While it runs, and after a restart that was itself cut off.
        let lost = parked.rescue(&file).unwrap();
        let found = |parked: &Parked| {
            let files = parked.files.get("a").into_iter().flatten();
            let records = files.flat_map(|file| Parked::records(file).unwrap());
            records.collect::<Vec<Record>>()
        };
        let saved = found(&parked);
        assert!(parked.first("a").is_none_or(|file| file.since == since));
        assert_eq!(lost, (records.len() - saved.len()) as u64);
        std::fs::write(&file.path, &content).unwrap();
        let parked = Parked::open(directory.path().into(), Kind::Waiting).unwrap();
        assert_eq!(found(&parked), saved);
        assert!(!file.path.exists());
        for record in &saved {
            assert!(records.contains(&(record.offset, record.payload.clone())));
        }
        let rest = std::fs::read(file.path.with_extension(DAMAGED)).unwrap_or_default();
        (saved.iter().map(|record| record.offset).collect(), rest)
    }

    fn place(content: &[u8], part: &[u8]) -> usize {
        content
            .windows(part.len())
            .position(|at| at == part)
            .unwrap()
    }

    #[test]
    fn whole_records_are_read_out_of_a_damaged_file() {
        let records = events(1..6);
        let (left, rest) = damaged(&records, |content| {
            let at = place(content, &records[2].1);
            content[at + 40] ^= 1;
        });
        assert_eq!(left, [1, 2, 4, 5]);
        // Only that one is kept, behind the header.
        assert!(rest.len() < records[2].1.len() + 1000 && !rest.is_empty());
        assert!(!rest.windows(7).any(|text| text == b"event 2"));

        // Cut off, as when a disk loses the end.
        let (left, rest) = damaged(&records, |content| {
            let at = place(content, &records[3].1);
            content.truncate(at + 10);
        });
        assert_eq!(left, [1, 2, 3]);
        assert!(rest.ends_with(&records[3].1[..10]));

        // The first header: another project, or no JSON.
        for damage in [b'b', 0] {
            let (left, rest) = damaged(&records, |content| {
                let at = place(content, b"\"token\":\"a\"") + 9;
                content[at] = damage;
            });
            assert_eq!((left, rest.len()), (vec![1, 2, 3, 4, 5], 0));
        }
        // Nothing at all.
        let (left, rest) = damaged(&records, |content| content.fill(0));
        assert!(left.is_empty() && !rest.is_empty());
    }

    #[test]
    fn files_survive_a_restart_in_order() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(set_aside(directory.path()).unwrap(), None);
        let path = directory.path().join("ingest/parked");
        let mut parked = Parked::open(path.clone(), Kind::Parked).unwrap();
        assert!(parked.is_empty());
        let record = |n: u64| (n, Bytes::from(format!("record\n{n}")));
        parked
            .add("a", "batch-2", &[record(12), record(14)], None)
            .unwrap();
        parked.add("a", "batch-1", &[record(3)], None).unwrap();
        parked.add("b", "batch-1", &[record(4)], None).unwrap();
        parked.add("b", "batch-1", &[record(4)], None).unwrap();
        std::fs::write(path.join("cut.new"), "x").unwrap();
        std::fs::write(path.join("damaged"), "0123456789").unwrap();

        let count = set_aside(directory.path()).unwrap().unwrap();
        assert_eq!(count, BTreeMap::from([("a".into(), 3), ("b".into(), 1)]));
        assert!(path.join("cut.new").exists() && path.join("damaged").exists());

        let mut parked = Parked::open(path.clone(), Kind::Parked).unwrap();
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

    #[test]
    fn a_batch_that_is_decided_again_can_let_others_wait() {
        let directory = tempfile::tempdir().unwrap();
        let mut waiting = Parked::open(directory.path().into(), Kind::Waiting).unwrap();
        let records = events(0..3);
        for some in [&records[..1], &records[..1], &records[1..]] {
            waiting.add("a", "batch", some, None).unwrap();
        }
        let waiting = Parked::open(directory.path().into(), Kind::Waiting).unwrap();
        assert_eq!(waiting.size_of("a").0, 2);
        let offsets = waiting.files["a"]
            .iter()
            .map(|file| (file.first, file.count));
        assert_eq!(offsets.collect::<Vec<_>>(), [(0, 1), (1, 2)]);
    }
}
