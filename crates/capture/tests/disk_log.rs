//! The log on a real disk, with real processes.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use Consumer::{Ingest, Mirror};
use Stream::{Events, Replay};
use app_capture::disk_log::{Config, DiskLog, Level, Limits, read_id, reset_to_copy};
use app_core::log::{Consumer, DurableLog, Entry, LogError, Offset, Position, Start, Stream};
use app_core::testing::{assert_token, check_log_contract};
use bytes::Bytes;

const CHILD_DIR: &str = "DISK_LOG_CHILD_DIR";

/// Small segments that are deleted as soon as they are consumed.
fn small(dir: &Path) -> Config {
    let limits = Limits {
        max_bytes: 1 << 30,
        min_free_bytes: 0,
        retention: Duration::ZERO,
    };
    Config {
        streams: vec![(Stream::Events, limits), (Stream::Replay, limits)],
        segment_bytes: 64 * 1024,
        ..Config::new(dir, 0)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn meets_the_contract() {
    let dir = tempfile::tempdir().unwrap();
    let new = dir.path().join("not/there/yet");
    check_log_contract(async || DiskLog::open(Config::new(&new, 20 << 30)).await).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn meets_the_contract_when_it_deletes_early() {
    let dir = tempfile::tempdir().unwrap();
    check_log_contract(async || DiskLog::open(small(dir.path())).await).await;
}

/// Lines of the child: `a offset id` for an acknowledged record, `p offset id` for
/// a consumed one, `c offset` for a commit that is done.
fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    // One write, so that a kill cannot mix up lines.
    out.write_all(format!("{line}\n").as_bytes()).unwrap();
    out.flush().unwrap();
}

fn id_of(payload: &[u8]) -> String {
    let text = std::str::from_utf8(payload).unwrap();
    text.split(' ').next().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "started by the tests that kill it"]
async fn child() {
    let Ok(dir) = std::env::var(CHILD_DIR) else {
        return;
    };
    let log = Arc::new(DiskLog::open(small(Path::new(&dir))).await.unwrap());
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    say("ready");
    for caller in 0..16_usize {
        let log = Arc::clone(&log);
        tokio::spawn(async move {
            let run = std::process::id();
            for n in 0..usize::MAX {
                let ids: Vec<_> = (0..1 + n % 3)
                    .map(|part| format!("{run}-{caller}-{n}-{part}"))
                    .collect();
                let filler = "x".repeat((n * 37 + caller * 501) % 3000);
                let records = ids.iter().map(|id| format!("{id} {filler}").into());
                let first = log.append(Events, records.collect()).await.unwrap();
                for (offset, id) in (first..).zip(ids) {
                    say(&format!("a {offset} {id}"));
                }
            }
        });
    }
    loop {
        let position = log.position(Events, Ingest).await.unwrap();
        let mut next = position.committed;
        let end = match position.prepared {
            Some(end) => end,
            None => {
                log.wait_for(Events, next).await.unwrap();
                let end = log.read(Events, next, None, 100_000).await.unwrap().next;
                log.prepare(Events, Ingest, end).await.unwrap();
                end
            }
        };
        while next < end {
            let batch = log.read(Events, next, Some(end), 50_000).await.unwrap();
            for entry in batch.entries {
                let Entry::Record(record) = entry else {
                    panic!("{entry:?}")
                };
                say(&format!("p {} {}", record.offset, id_of(&record.payload)));
            }
            next = batch.next;
        }
        log.commit(Events, Ingest, end).await.unwrap();
        say(&format!("c {end}"));
    }
}

fn start_child(dir: &Path) -> (Child, BufReader<std::process::ChildStdout>) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["child", "--exact", "--ignored", "--nocapture"])
        .env(CHILD_DIR, dir)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("ready") {
        line.clear();
        assert!(lines.read_line(&mut line).unwrap() > 0, "the child stopped");
    }
    (child, lines)
}

#[tokio::test(flavor = "multi_thread")]
async fn kill_loses_and_repeats_nothing() {
    let rounds = std::env::var("DISK_LOG_KILLS").map_or(40, |n| n.parse().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let mut acknowledged: BTreeMap<Offset, String> = BTreeMap::new();
    let mut consumed: BTreeMap<Offset, String> = BTreeMap::new();
    let mut committed = 0;
    for round in 0..rounds {
        let (mut child, mut lines) = start_child(dir.path());
        let reader = std::thread::spawn(move || {
            let mut complete = Vec::new();
            let mut line = String::new();
            while lines.read_line(&mut line).unwrap() > 0 {
                if line.ends_with('\n') {
                    complete.push(std::mem::take(&mut line));
                }
            }
            complete
        });
        let wait = rand::random::<u64>() % 120_000;
        tokio::time::sleep(Duration::from_micros(wait)).await;
        child.kill().unwrap();
        child.wait().unwrap();
        for line in reader.join().unwrap() {
            let mut words = line.split_whitespace();
            let kind = words.next().unwrap_or_default();
            let mut offset = || words.next().unwrap().parse::<Offset>().unwrap();
            match kind {
                "a" => {
                    let before = acknowledged.insert(offset(), words.next().unwrap().into());
                    assert_eq!(before, None, "an offset was used twice");
                }
                "p" => {
                    let (offset, id) = (offset(), words.next().unwrap().to_owned());
                    // A batch that was interrupted is read again, and is the same.
                    let before = consumed.insert(offset, id.clone());
                    assert!(before.is_none_or(|before| before == id));
                }
                "c" => committed = offset(),
                _ => {}
            }
        }

        let log = DiskLog::open(small(dir.path())).await.unwrap();
        let position = log.position(Events, Ingest).await.unwrap();
        assert!(position.committed >= committed, "round {round}");
        let bounds = log.bounds(Events).await.unwrap();
        assert!(bounds.start <= position.committed);
        let mut stored = consumed.clone();
        stored.retain(|&offset, _| offset < bounds.start);
        let mut next = bounds.start;
        while next < bounds.end {
            let batch = log.read(Events, next, None, 1 << 20).await.unwrap();
            for entry in batch.entries {
                let Entry::Record(record) = entry else {
                    panic!("round {round}: {entry:?}")
                };
                stored.insert(record.offset, id_of(&record.payload));
            }
            next = batch.next;
        }
        for (offset, id) in &acknowledged {
            assert_eq!(stored.get(offset), Some(id), "round {round}, {offset}");
        }
        for (offset, id) in &consumed {
            assert_eq!(stored.get(offset), Some(id), "round {round}, {offset}");
        }
        let unique: HashSet<_> = stored.values().collect();
        assert_eq!(unique.len(), stored.len(), "a record is there twice");
        assert_eq!(stored.len() as u64, bounds.end, "a gap");
        assert_eq!(log.metrics().streams[0].lost_records, 0);
    }
    assert!(acknowledged.len() > 10 * rounds, "too few records");
    println!(
        "{rounds} kills, {} acknowledged, {} consumed",
        acknowledged.len(),
        consumed.len()
    );
}

#[tokio::test]
async fn a_second_process_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (mut child, _lines) = start_child(dir.path());
    let error = DiskLog::open(small(dir.path())).await.err().unwrap();
    assert!(error.to_string().contains("another process"), "{error}");
    child.kill().unwrap();
    child.wait().unwrap();
    let log = DiskLog::open(small(dir.path())).await.unwrap();
    // And the other way round.
    let mut second = Command::new(std::env::current_exe().unwrap());
    second.args(["child", "--exact", "--ignored"]);
    second.env(CHILD_DIR, dir.path());
    let output = second.output().unwrap();
    assert!(!output.status.success());
    drop(log);
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[tokio::test]
async fn a_restored_copy_gets_its_own_id() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (dir.path().join("first"), dir.path().join("second"));
    let log = DiskLog::open(small(&first)).await.unwrap();
    let id = log.log_id().to_owned();
    let records = vec![Bytes::from("a"), Bytes::from("b")];
    log.append(Events, records).await.unwrap();
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    log.prepare(Events, Ingest, 2).await.unwrap();
    // A backup of a log that is in use.
    copy(&first, &second);
    std::fs::remove_file(second.join("id")).unwrap();
    let restored = DiskLog::open(small(&second)).await.unwrap();
    let new_id = restored.log_id().to_owned();
    assert_ne!(new_id, id);
    let position = restored.position(Events, Ingest).await.unwrap();
    assert_eq!(position, log.position(Events, Ingest).await.unwrap());
    let batch = restored.read(Events, 0, None, 1000).await.unwrap();
    assert_eq!(batch, log.read(Events, 0, None, 1000).await.unwrap());
    drop((log, restored));
    let again = DiskLog::open(small(&second)).await.unwrap();
    assert_eq!(again.log_id(), new_id);
    let again = DiskLog::open(small(&first)).await.unwrap();
    assert_eq!(again.log_id(), id);
}

/// Commits everything.
async fn drain(log: &DiskLog, stream: Stream, consumer: Consumer) {
    let end = log.bounds(stream).await.unwrap().end;
    log.commit(stream, consumer, end).await.unwrap();
}

fn at(committed: Offset, prepared: Option<Offset>) -> Position {
    Position {
        committed,
        prepared,
    }
}

#[tokio::test]
async fn ingestion_can_go_back_to_a_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (live, backup) = (dir.path().join("live"), dir.path().join("backup"));
    let keep = |retention| {
        let mut config = small(&live);
        for (_, limits) in &mut config.streams {
            limits.retention = retention;
        }
        config
    };
    let hour = Duration::from_secs(3600);
    let log = DiskLog::open(keep(hour)).await.unwrap();
    for stream in [Events, Replay] {
        log.append(stream, vec![Bytes::from("before"); 5])
            .await
            .unwrap();
    }
    for consumer in [Ingest, Mirror] {
        log.register(Events, consumer, Start::Oldest).await.unwrap();
    }
    log.commit(Events, Ingest, 2).await.unwrap();
    let token = log.prepare(Events, Ingest, 4).await.unwrap();
    copy(&live, &backup);
    std::fs::rename(backup.join("id"), backup.join("copy-of")).unwrap();
    assert_eq!(read_id(&live).unwrap().unwrap(), log.log_id());
    assert_eq!(read_id(&backup).unwrap().unwrap(), log.log_id());

    log.commit(Events, Ingest, 4).await.unwrap();
    log.append(Events, vec![Bytes::from("after")])
        .await
        .unwrap();
    // This consumer is newer than the copy.
    log.register(Replay, Ingest, Start::End).await.unwrap();
    for (stream, consumer) in [(Events, Ingest), (Events, Mirror)] {
        drain(&log, stream, consumer).await;
    }
    let in_use = reset_to_copy(&live, &backup).await.unwrap_err();
    assert!(in_use.to_string().contains("stop the app"), "{in_use}");
    assert_eq!(log.position(Events, Ingest).await.unwrap(), at(6, None));
    drop(log);

    let nothing = reset_to_copy(&live, dir.path()).await.unwrap_err();
    assert!(nothing.to_string().contains("no log"), "{nothing}");
    let done = reset_to_copy(&live, &backup).await.unwrap();
    let expected = [(Events, at(2, Some(4))), (Replay, at(0, None))];
    assert_eq!(done, expected);
    let log = DiskLog::open(keep(hour)).await.unwrap();
    let again = log.prepare(Events, Ingest, 4).await.unwrap();
    assert_eq!(again, token, "the batch keeps its token");
    for (stream, position) in expected {
        assert_eq!(log.position(stream, Ingest).await.unwrap(), position);
    }
    assert_eq!(log.position(Events, Mirror).await.unwrap(), at(6, None));
    let batch = log.read(Events, 2, None, 1000).await.unwrap();
    assert_eq!((batch.entries.len(), batch.next), (4, 6));

    // Once a stream has deleted what it needs, no stream changes.
    log.commit(Events, Ingest, 4).await.unwrap();
    drain(&log, Replay, Ingest).await;
    drop(log);
    let log = DiskLog::open(keep(Duration::ZERO)).await.unwrap();
    log.append(Replay, vec![Bytes::from("later")])
        .await
        .unwrap();
    log.position(Replay, Ingest).await.unwrap();
    log.position(Replay, Ingest).await.unwrap();
    assert_eq!(log.bounds(Replay).await.unwrap(), 5..6);
    drop(log);
    let gone = reset_to_copy(&live, &backup).await.unwrap_err();
    assert!(matches!(gone, LogError::OutOfRange { .. }), "{gone}");
    let log = DiskLog::open(keep(hour)).await.unwrap();
    assert_eq!(log.position(Events, Ingest).await.unwrap(), at(4, None));
    assert_eq!(log.position(Replay, Ingest).await.unwrap(), at(5, None));
}

#[tokio::test]
async fn a_batch_keeps_its_token_when_the_log_gets_a_new_id() {
    let dir = tempfile::tempdir().unwrap();
    let log = DiskLog::open(small(dir.path())).await.unwrap();
    let old_id = log.log_id().to_owned();
    log.append(Events, vec![Bytes::new(); 5]).await.unwrap();
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    log.register(Events, Mirror, Start::Oldest).await.unwrap();
    let old = log.prepare(Events, Ingest, 3).await.unwrap();
    assert_token(&old, &old_id, "events:ingest:0-3");
    drop(log);
    // As in a copy.
    std::fs::rename(dir.path().join("id"), dir.path().join("copy-of")).unwrap();
    for _ in 0..2 {
        let log = DiskLog::open(small(dir.path())).await.unwrap();
        assert_ne!(log.log_id(), old_id);
        assert_eq!(log.prepare(Events, Ingest, 3).await.unwrap(), old);
    }
    let log = DiskLog::open(small(dir.path())).await.unwrap();
    // Changes to another consumer do not touch it.
    let mirror = log.prepare(Events, Mirror, 5).await.unwrap();
    assert_token(&mirror, log.log_id(), "events:mirror:0-5");
    assert_eq!(log.prepare(Events, Ingest, 3).await.unwrap(), old);
    log.commit(Events, Ingest, 3).await.unwrap();
    let new = log.prepare(Events, Ingest, 5).await.unwrap();
    assert_token(&new, log.log_id(), "events:ingest:3-5");
}

#[tokio::test]
async fn a_copy_of_another_log_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    for name in ["log", "other"] {
        let log = DiskLog::open(small(&path(name))).await.unwrap();
        log.append(Events, vec![Bytes::new(); 5]).await.unwrap();
        log.register(Events, Ingest, Start::At(3)).await.unwrap();
    }
    let backup = |from: &str, to: &str| {
        copy(&path(from), &path(to));
        std::fs::rename(path(to).join("id"), path(to).join("copy-of")).unwrap();
    };
    backup("log", "backup");
    backup("other", "other-backup");
    let refused = async |log: &str, copy: &str| {
        let error = reset_to_copy(path(log), path(copy)).await.unwrap_err();
        assert!(error.to_string().contains("not a copy"), "{error}");
    };
    refused("log", "other-backup").await;
    reset_to_copy(path("log"), path("backup")).await.unwrap();

    // Once a copy has replaced a log and goes on, it is a log of its own.
    copy(&path("backup"), &path("restored"));
    drop(DiskLog::open(small(&path("restored"))).await.unwrap());
    refused("restored", "backup").await;
    backup("restored", "restored-backup");
    refused("log", "restored-backup").await;
    reset_to_copy(path("restored"), path("restored-backup"))
        .await
        .unwrap();

    // The other way round: the copy does not have what the log prepared since.
    let log = DiskLog::open(small(&path("log"))).await.unwrap();
    log.append(Events, vec![Bytes::new(); 5]).await.unwrap();
    log.prepare(Events, Ingest, 9).await.unwrap();
    drop(log);
    let missing = reset_to_copy(path("backup"), path("log"))
        .await
        .unwrap_err();
    assert!(matches!(missing, LogError::OutOfRange { .. }), "{missing}");
    let log = DiskLog::open(small(&path("log"))).await.unwrap();
    log.reset(Events, Ingest, Start::At(3)).await.unwrap();
    drop(log);

    std::fs::remove_file(path("backup").join("copy-of")).unwrap();
    refused("log", "backup").await;
    let log = DiskLog::open(small(&path("log"))).await.unwrap();
    assert_eq!(log.position(Events, Ingest).await.unwrap(), at(3, None));
}

/// The same as with the simulated disk, but with real directories.
#[tokio::test]
async fn notices_when_its_directory_moves() {
    let dir = tempfile::tempdir().unwrap();
    let (place, away) = (dir.path().join("log"), dir.path().join("away"));
    let log = DiskLog::open(small(&place)).await.unwrap();
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    for n in 0..20 {
        let record = Bytes::from(vec![n; 9000]);
        log.append(Events, vec![record]).await.unwrap();
    }
    std::fs::rename(&place, &away).unwrap();
    let batch = log.read(Events, 0, None, 1 << 20).await.unwrap();
    assert!(batch.entries.iter().all(|e| matches!(e, Entry::Record(_))));
    assert_eq!(batch.entries.len(), 20);
    let commit = log.commit(Events, Ingest, 20).await;
    assert!(matches!(commit, Err(LogError::Io(_))));
    let append = log.append(Events, vec![Bytes::new()]).await;
    assert!(matches!(append, Err(LogError::Unavailable(_))));
    std::fs::rename(&away, &place).unwrap();
    // Like after any failed commit, asking makes sure that it did not happen.
    assert_eq!(log.position(Events, Ingest).await.unwrap(), at(0, None));
    drop(log);
    let log = DiskLog::open(small(&place)).await.unwrap();
    assert_eq!(log.position(Events, Ingest).await.unwrap(), at(0, None));

    std::fs::remove_dir_all(&place).unwrap();
    // It has no segment yet, and cannot create one.
    let append = log.append(Events, vec![Bytes::new()]).await;
    assert!(matches!(append, Err(LogError::Io(_))));
}

/// Fills a real file system up to the last block.
#[tokio::test]
#[ignore = "needs DISK_LOG_SMALL_DIR on a file system of about 20 MB"]
async fn a_full_file_system_stops_only_appends() {
    let small_dir = std::env::var("DISK_LOG_SMALL_DIR").unwrap();
    let dir = Path::new(&small_dir).join("log");
    let mut log = DiskLog::open(small(&dir)).await.unwrap();
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    for round in 0..3 {
        // Later there may be no room for a new file, not even an empty one.
        let blocker = Path::new(&small_dir).join("blocker");
        let mut file = std::fs::File::create(&blocker).unwrap();
        let mut count = 0;
        loop {
            let record = Bytes::from(vec![round; 20_000]);
            match log.append(Events, vec![record]).await {
                Ok(_) => count += 1,
                Err(LogError::Full) => break,
                Err(error) => panic!("{error}"),
            }
        }
        assert!(count > 100, "only {count}");
        assert_eq!(log.metrics().streams[0].level, Level::Full);
        while file.write_all(&[1; 512]).is_ok() {}
        let _ = file.sync_all();

        drop(log);
        log = DiskLog::open(small(&dir)).await.unwrap();
        let mut position = log.position(Events, Ingest).await.unwrap();
        let end = log.bounds(Events).await.unwrap().end;
        while position.committed < end {
            let batch = log
                .read(Events, position.committed, None, 1 << 20)
                .await
                .unwrap();
            assert!(batch.entries.iter().all(|e| matches!(e, Entry::Record(_))));
            log.prepare(Events, Ingest, batch.next).await.unwrap();
            log.commit(Events, Ingest, batch.next).await.unwrap();
            position = log.position(Events, Ingest).await.unwrap();
        }
        std::fs::remove_file(blocker).unwrap();
        log.append(Events, vec![Bytes::from("again")])
            .await
            .unwrap();
        println!("round {round}: {count} records until it was full");
    }
}

/// Somebody goes on with an older copy, with the same id. ClickHouse knows the tokens that
/// the log gave out since then.
#[tokio::test]
async fn an_older_copy_gives_no_token_twice() {
    let dir = tempfile::tempdir().unwrap();
    let (now, older) = (dir.path().join("now"), dir.path().join("older"));
    let open = async |path: &std::path::Path| DiskLog::open(small(path)).await.unwrap();
    let log = open(&now).await;
    log.append(Events, vec![Bytes::new(); 2]).await.unwrap();
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    drop(log);
    copy(&now, &older);
    let mut tokens = vec![];
    for path in [&now, &older] {
        let log = open(path).await;
        log.append(Events, vec![Bytes::new()]).await.unwrap();
        tokens.push(log.prepare(Events, Ingest, 3).await.unwrap());
    }
    assert_ne!(tokens[0], tokens[1]);
}
