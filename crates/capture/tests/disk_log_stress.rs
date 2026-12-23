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

/// Reports `a stream offset id` for acknowledged records, `p stream consumer offset
/// id` for consumed ones, `t token hash` for batches, `c stream consumer offset` for
/// commits, and `r stream consumer offset` before a reset.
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
    let name = format!("{} {}", stream.name(), consumer.name());
    loop {
        let position = log.position(stream, consumer).await.unwrap();
        let start = position.committed;
        let end = match position.prepared {
            Some(end) => end,
            None if consumer == Mirror && below(150) == 0 => {
                let bounds = log.bounds(stream).await.unwrap();
                // Only back: a jump ahead would skip records that nobody reads then.
                let back = bounds.start + below(start - bounds.start + 1);
                say(&format!("r {name} {back}\n"));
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
                lines += &format!("p {name} {} {id}\n", record.offset);
            }
            assert_eq!(next, batch.next);
        }
        say(&format!("{lines}t {token} {hash}\n"));
        log.commit(stream, consumer, end).await.unwrap();
        say(&format!("c {name} {end}\n"));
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
    /// By consumer.
    consumed: HashMap<String, Records>,
    /// Contents of the batch of each token.
    batches: HashMap<String, String>,
    /// By stream and consumer: it cannot have less after a restart.
    committed: HashMap<(String, String), Offset>,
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
            ["p", stream, consumer, offset, id] => {
                let key = (stream.to_owned(), number(offset));
                let consumed = self.consumed.entry(consumer.to_owned()).or_default();
                same(consumed.insert(key, id.to_owned()), id);
            }
            ["t", token, hash] => {
                same(self.batches.insert(token.into(), hash.into()), hash);
            }
            ["c", stream, consumer, end] => {
                let key = (stream.to_owned(), consumer.to_owned());
                self.committed.insert(key, number(end));
            }
            ["r", stream, consumer, back] => {
                let key = (stream.to_owned(), consumer.to_owned());
                let committed = self.committed.entry(key).or_default();
                *committed = number(back).min(*committed);
            }
            _ => {}
        }
    }

    /// Everything that was acknowledged is there, or was consumed by everybody and
    /// deleted. A copy ends earlier.
    async fn check(&mut self, dir: &Path, is_copy: bool) {
        let log = DiskLog::open(config(dir)).await.unwrap();
        for stream in [Events, Replay] {
            let name = stream.name();
            // Nobody moves these now, so nothing from here on may be deleted.
            let mut needed = Offset::MAX;
            for consumer in [Ingest, Mirror] {
                let committed = log.position(stream, consumer).await.unwrap().committed;
                let key = (name.to_owned(), consumer.name().to_owned());
                let before = self.committed.get(&key).copied().unwrap_or(0);
                assert!(
                    is_copy || committed >= before,
                    "{key:?} {committed} {before}"
                );
                needed = needed.min(committed);
            }
            let bounds = log.bounds(stream).await.unwrap();
            assert!(bounds.start <= needed, "{name} {bounds:?} {needed}");
            let (mut next, mut here) = (bounds.start, HashMap::new());
            while next < bounds.end {
                let batch = match log.read(stream, next, None, 1 << 20).await {
                    Ok(batch) => batch,
                    // The log deletes expired segments also now. What it deletes is
                    // checked below, like everything else that is not here.
                    Err(LogError::OutOfRange { first, .. }) if next < first && first <= needed => {
                        next = first;
                        continue;
                    }
                    Err(error) => panic!("{name} {next}, needed {needed}: {error:?}"),
                };
                for entry in batch.entries {
                    let Entry::Record(record) = entry else {
                        panic!("copy: {is_copy}, {entry:?}")
                    };
                    assert_eq!(record.offset, next);
                    next += 1;
                    here.insert(record.offset, id_of(&record.payload));
                }
                assert_eq!(next, batch.next);
            }
            let kept = log.bounds(stream).await.unwrap().start;
            assert!(kept <= needed, "{name} {kept} {needed}");
            let consumed = self.consumed.values().flatten();
            for ((of, offset), id) in self.stored.iter().chain(consumed) {
                if of != name || (is_copy && *offset >= bounds.end) {
                    continue;
                }
                if let Some(found) = here.get(offset) {
                    assert_eq!(found, id, "{name} {offset} {is_copy}");
                    continue;
                }
                assert!(*offset < kept, "{name} {offset} is gone, {kept} {is_copy}");
                for consumer in [Ingest, Mirror] {
                    let consumed = self.consumed.get(consumer.name());
                    let read = consumed.and_then(|c| c.get(&(of.clone(), *offset)));
                    let consumer = consumer.name();
                    assert_eq!(read, Some(id), "{name} {offset} not read by {consumer}");
                }
            }
            if !is_copy {
                for (offset, id) in here {
                    self.note(&format!("a {name} {offset} {id}"));
                }
            }
        }
        for metrics in log.metrics().streams {
            // Nothing is written here, so there is no reason to delete early.
            assert_eq!((metrics.lost_records, metrics.deleted_early), (0, 0));
        }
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
    // On a busy machine, few rounds do much: then it takes longer, not less.
    let enough = |seen: &Seen| seen.stored.len() > 100 && !seen.batches.is_empty();
    while start.elapsed() < duration || (!enough(&seen) && start.elapsed() < duration * 10) {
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
                        let key = (stream.name().to_owned(), Ingest.name().to_owned());
                        seen.committed.insert(key, position.committed);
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
    assert!(enough(&seen));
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
