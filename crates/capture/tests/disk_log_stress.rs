//! Everything at once on a real disk: both streams, two consumers, a small log that
//! is often full, resets, callers that give up, large records, `kill -9`, and
//! copies of the stopped process.
#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use Consumer::{Ingest, Mirror};
use Stream::{Events, Replay};
use app_capture::disk_log::{Config, DiskLog, Limits, reset_to_copy};
use app_core::log::{Consumer, DurableLog, Entry, LogError, Offset, Start, Stream};
use bytes::Bytes;
use rand::RngExt;
use tokio::time::timeout;

const CHILD_DIR: &str = "DISK_LOG_STRESS_DIR";

fn config(dir: &Path) -> Config {
    let limits = Limits {
        max_bytes: 4 << 20,
        min_free_bytes: 0,
        retention: Duration::from_millis(300),
    };
    Config {
        streams: vec![(Events, limits), (Replay, limits)],
        segment_bytes: 300 << 10,
        segment_age: Duration::from_millis(150),
        queue_bytes: 2 << 20,
        ..Config::new(dir, 0)
    }
}

fn below(n: u64) -> u64 {
    rand::rng().random_range(0..n)
}

/// The payload follows from its id and length, so any change shows.
fn payload(id: &str, len: usize) -> Bytes {
    let mut out = format!("{id} {len} ").into_bytes();
    let mut x = crc32c::crc32c(id.as_bytes()) | 1;
    while out.len() < len {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        out.extend(x.to_le_bytes());
    }
    out.into()
}

fn id_of(found: &[u8]) -> String {
    let words: Vec<_> = found.splitn(3, |&byte| byte == b' ').collect();
    let id = std::str::from_utf8(words[0]).unwrap().to_owned();
    let len = std::str::from_utf8(words[1]).unwrap().parse().unwrap();
    assert_eq!(found, &payload(&id, len)[..], "the payload has changed");
    id
}

fn say(lines: &str) {
    let mut out = std::io::stdout().lock();
    out.write_all(lines.as_bytes()).unwrap();
    out.flush().unwrap();
}

/// Reports `a stream offset id` for acknowledged records, `p stream offset id` for
/// consumed ones, `t token hash` for batches, `c stream offset` for commits.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "started by the stress test"]
async fn child() {
    let Ok(dir) = std::env::var(CHILD_DIR) else {
        return;
    };
    let log = Arc::new(DiskLog::open(config(Path::new(&dir))).await.unwrap());
    for stream in [Events, Replay] {
        for consumer in [Ingest, Mirror] {
            log.register(stream, consumer, Start::Oldest).await.unwrap();
        }
    }
    say("ready\n");
    for caller in 0..14 {
        tokio::spawn(produce(Arc::clone(&log), caller));
    }
    for stream in [Events, Replay] {
        for consumer in [Ingest, Mirror] {
            tokio::spawn(consume(Arc::clone(&log), stream, consumer));
        }
    }
    std::future::pending::<()>().await;
}

async fn produce(log: Arc<DiskLog>, caller: u64) {
    let stream = if caller.is_multiple_of(3) {
        Replay
    } else {
        Events
    };
    let run = std::process::id();
    for n in 0..u64::MAX {
        let ids = (0..1 + below(4)).map(|part| format!("{run}-{caller}-{n}-{part}"));
        let ids: Vec<_> = ids.collect();
        let size = || match below(60) {
            0 => 400_000 + below(200_000),
            1..10 => below(20_000),
            _ => below(300),
        };
        let records = ids.iter().map(|id| payload(id, size() as usize)).collect();
        let append = log.append(stream, records);
        let result = if below(6) == 0 {
            match timeout(Duration::from_micros(below(3000)), append).await {
                Ok(result) => result,
                Err(_) => continue,
            }
        } else {
            append.await
        };
        match result {
            Ok(first) => {
                let name = stream.name();
                let lines = (first..).zip(&ids);
                let lines = lines.map(|(offset, id)| format!("a {name} {offset} {id}\n"));
                say(&lines.collect::<String>());
            }
            Err(LogError::Full) => tokio::time::sleep(Duration::from_millis(3)).await,
            Err(error) => panic!("append: {error}"),
        }
    }
}

async fn consume(log: Arc<DiskLog>, stream: Stream, consumer: Consumer) {
    let name = stream.name();
    loop {
        let position = log.position(stream, consumer).await.unwrap();
        let start = position.committed;
        let end = match position.prepared {
            Some(end) => end,
            None if consumer == Mirror && below(150) == 0 => {
                let bounds = log.bounds(stream).await.unwrap();
                let back = bounds.start + below(bounds.end - bounds.start + 1);
                match log.reset(stream, consumer, Start::At(back)).await {
                    Ok(_) | Err(LogError::OutOfRange { .. }) => continue,
                    Err(error) => panic!("reset: {error}"),
                }
            }
            None => {
                log.wait_for(stream, start).await.unwrap();
                let bytes = 1 + below(400_000) as usize;
                log.read(stream, start, None, bytes).await.unwrap().next
            }
        };
        let prepare = log.prepare(stream, consumer, end);
        let token = if below(8) == 0 {
            match timeout(Duration::from_micros(below(500)), prepare).await {
                Ok(token) => token.unwrap(),
                Err(_) => continue,
            }
        } else {
            prepare.await.unwrap()
        };
        let (mut next, mut hash, mut lines) = (start, 0, String::new());
        while next < end {
            let bytes = 1 + below(300_000) as usize;
            let batch = log.read(stream, next, Some(end), bytes).await.unwrap();
            for entry in batch.entries {
                let Entry::Record(record) = entry else {
                    panic!("{entry:?}")
                };
                assert_eq!(record.offset, next);
                next += 1;
                let id = id_of(&record.payload);
                hash = crc32c::crc32c_append(hash, id.as_bytes());
                if consumer == Ingest {
                    lines += &format!("p {name} {} {id}\n", record.offset);
                }
            }
            assert_eq!(next, batch.next);
        }
        say(&format!("{lines}t {token} {hash}\n"));
        log.commit(stream, consumer, end).await.unwrap();
        if consumer == Ingest {
            say(&format!("c {name} {end}\n"));
        }
        if below(20) == 0 {
            tokio::time::sleep(Duration::from_millis(below(60))).await;
        }
    }
}

type Records = HashMap<(String, Offset), String>;

#[derive(Default)]
struct Seen {
    /// Acknowledged, or found in the log.
    stored: Records,
    consumed: Records,
    /// Contents of the batch of each token.
    batches: HashMap<String, String>,
    committed: HashMap<String, Offset>,
}

impl Seen {
    fn note(&mut self, line: &str) {
        let words: Vec<_> = line.split_whitespace().collect();
        let number = |word: &str| word.parse::<Offset>().unwrap();
        let same = |before: Option<String>, now: &str| {
            let same = before.as_ref().is_none_or(|before| before == now);
            assert!(same, "{line}: was {before:?}");
        };
        match words[..] {
            ["a", stream, offset, id] => {
                let key = (stream.to_owned(), number(offset));
                same(self.stored.insert(key, id.to_owned()), id);
            }
            ["p", stream, offset, id] => {
                let key = (stream.to_owned(), number(offset));
                same(self.consumed.insert(key, id.to_owned()), id);
            }
            ["t", token, hash] => {
                same(self.batches.insert(token.into(), hash.into()), hash);
            }
            ["c", stream, end] => {
                self.committed.insert(stream.into(), number(end));
            }
            _ => {}
        }
    }

    /// Everything that was acknowledged is there, or was consumed and deleted. A
    /// copy ends earlier.
    async fn check(&mut self, dir: &Path, is_copy: bool) {
        let log = DiskLog::open(config(dir)).await.unwrap();
        for stream in [Events, Replay] {
            let name = stream.name();
            let position = log.position(stream, Ingest).await.unwrap();
            let bounds = log.bounds(stream).await.unwrap();
            assert!(bounds.start <= position.committed);
            if !is_copy {
                assert!(position.committed >= self.committed.get(name).copied().unwrap_or(0));
            }
            let (mut next, mut here) = (bounds.start, HashMap::new());
            while next < bounds.end {
                let batch = log.read(stream, next, None, 1 << 20).await.unwrap();
                for entry in batch.entries {
                    let Entry::Record(record) = entry else {
                        panic!("copy: {is_copy}, {entry:?}")
                    };
                    here.insert(record.offset, id_of(&record.payload));
                }
                next = batch.next;
            }
            for ((of, offset), id) in self.stored.iter().chain(&self.consumed) {
                if of != name || (is_copy && *offset >= bounds.end) {
                    continue;
                }
                if *offset >= bounds.start {
                    assert_eq!(here.get(offset), Some(id), "{name} {offset} {is_copy}");
                } else {
                    let read = self.consumed.get(&(of.clone(), *offset));
                    assert_eq!(read, Some(id), "{name} {offset} was deleted unread");
                }
            }
            if !is_copy {
                for (offset, id) in here {
                    self.note(&format!("a {name} {offset} {id}"));
                }
            }
        }
        let lost = log
            .metrics()
            .streams
            .iter()
            .map(|m| m.lost_records)
            .sum::<u64>();
        assert_eq!(lost, 0);
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn signal(pid: u32, signal: &str) {
    let mut kill = Command::new("kill");
    let status = kill.args([signal, &pid.to_string()]).status().unwrap();
    assert!(status.success());
}

async fn stress(duration: Duration) {
    let base = std::env::var_os("DISK_LOG_STRESS_BASE").unwrap_or(std::env::temp_dir().into());
    let base = tempfile::tempdir_in(base).unwrap();
    let dir = base.path().join("log");
    let backup = base.path().join("backup");
    let (mut seen, mut rounds, mut went_back) = (Seen::default(), 0, 0);
    let start = Instant::now();
    while start.elapsed() < duration {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["child", "--exact", "--ignored", "--nocapture"])
            .env(CHILD_DIR, &dir)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while !line.contains("ready") {
            line.clear();
            assert!(lines.read_line(&mut line).unwrap() > 0, "the child stopped");
        }
        let reader = std::thread::spawn(move || {
            let (mut complete, mut line) = (Vec::new(), String::new());
            while lines.read_line(&mut line).unwrap() > 0 {
                if line.ends_with('\n') {
                    complete.push(std::mem::take(&mut line));
                }
            }
            complete
        });
        tokio::time::sleep(Duration::from_millis(below(900))).await;
        let copied = rounds % 4 == 0;
        if copied {
            signal(child.id(), "-STOP");
            std::thread::sleep(Duration::from_millis(20));
            copy(&dir, &backup);
            signal(child.id(), "-CONT");
            std::fs::rename(backup.join("id"), backup.join("copy-of")).unwrap();
            tokio::time::sleep(Duration::from_millis(below(300))).await;
        }
        let ended = child.try_wait().unwrap();
        assert!(ended.is_none(), "the child stopped: {ended:?}");
        child.kill().unwrap();
        child.wait().unwrap();
        for line in reader.join().unwrap() {
            seen.note(&line);
        }
        if copied {
            let restored = base.path().join("restored");
            copy(&backup, &restored);
            seen.check(&restored, true).await;
            std::fs::remove_dir_all(&restored).unwrap();
            match reset_to_copy(&dir, &backup).await {
                Ok(positions) => {
                    went_back += 1;
                    for (stream, position) in positions {
                        let name = stream.name().to_owned();
                        seen.committed.insert(name, position.committed);
                    }
                }
                Err(LogError::OutOfRange { .. }) => {}
                Err(error) => panic!("{error}"),
            }
            std::fs::remove_dir_all(&backup).unwrap();
        }
        seen.check(&dir, false).await;
        rounds += 1;
    }
    assert!(seen.stored.len() > 100 && !seen.batches.is_empty());
    println!(
        "{rounds} kills, went back to a copy {went_back} times, {} records, {} batches",
        seen.stored.len(),
        seen.batches.len()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_short_stress_test() {
    stress(Duration::from_secs(6)).await;
}

/// `DISK_LOG_STRESS_SECONDS`, 180 by default. `DISK_LOG_STRESS_BASE` is the disk.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes minutes"]
async fn a_long_stress_test() {
    let seconds = std::env::var("DISK_LOG_STRESS_SECONDS");
    let seconds = seconds.map_or(180, |seconds| seconds.parse().unwrap());
    stress(Duration::from_secs(seconds)).await;
}
