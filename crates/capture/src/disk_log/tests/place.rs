//! Files and directories that move, vanish, cannot be read for a while, or are
//! shared with a copy.

use std::path::Path;
use std::time::Duration;

use app_core::log::{Consumer, DurableLog, Entry, LogError, Offset, Start, Stream};
use bytes::Bytes;

use super::super::fs::Fs;
use super::super::{Config, DiskLog};
use super::model::{open, small};
use super::sim::{ROOT, SimFs};
use Consumer::Ingest;
use Stream::Events;

const HOUR: Duration = Duration::from_secs(3600);

/// Reads fail for an hour before anything counts as lost.
fn patient() -> Config {
    let mut config = small();
    config.read_patience = HOUR;
    config.streams[0].1.retention = HOUR;
    config
}

fn record(n: u64) -> Bytes {
    Bytes::from(format!("{n:>900}"))
}

async fn append(log: &DiskLog, range: std::ops::Range<u64>) {
    let first = range.start;
    let records = range.map(record).collect();
    assert_eq!(log.append(Events, records).await.unwrap(), first);
}

fn segments(fs: &SimFs) -> Vec<String> {
    let names = fs.names("events").into_iter();
    let segments = names.filter(|name| name.ends_with(".seg"));
    segments.map(|name| format!("events/{name}")).collect()
}

/// Reads up to `end`, checks the records, and returns the lost offsets.
async fn lost(log: &DiskLog, start: Offset, end: Offset) -> Result<Vec<Offset>, LogError> {
    let (mut next, mut lost) = (start, Vec::new());
    while next < end {
        let batch = log.read(Events, next, Some(end), 2000).await?;
        for entry in batch.entries {
            match entry {
                Entry::Record(r) => assert_eq!((r.offset, &r.payload), (next, &record(next))),
                Entry::Lost { offsets, .. } => {
                    lost.extend(offsets.clone());
                    next = offsets.end - 1;
                }
            }
            next += 1;
        }
        next = batch.next;
    }
    Ok(lost)
}

#[tokio::test]
async fn a_directory_that_moves_for_a_moment_loses_nothing() {
    let fs = SimFs::new();
    let log = open(&fs, &patient()).unwrap();
    for n in 0..8 {
        append(&log, n..n + 1).await;
    }
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    fs.relocate(ROOT, "/away");
    // The open directory still has all files.
    assert_eq!(lost(&log, 0, 8).await.unwrap(), [0; 0]);
    let commit = log.commit(Events, Ingest, 8).await;
    assert!(matches!(commit, Err(LogError::Io(_))));
    fs.relocate("/away", ROOT);
    assert_eq!(log.position(Events, Ingest).await.unwrap().committed, 0);
    append(&log, 8..9).await;
    log.commit(Events, Ingest, 9).await.unwrap();

    // A new process would not find this record.
    fs.relocate(ROOT, "/away");
    let refused = log.append(Events, vec![record(9)]).await;
    assert!(matches!(refused, Err(LogError::Unavailable(_))));
    fs.relocate("/away", ROOT);
    let refused = log.append(Events, vec![record(9)]).await;
    assert!(matches!(refused, Err(LogError::Unavailable(_))));
    drop(log);
    let log = open(&fs, &patient()).unwrap();
    assert_eq!(log.position(Events, Ingest).await.unwrap().committed, 9);
    assert_eq!(lost(&log, 0, 9).await.unwrap(), [0; 0]);
}

#[tokio::test]
async fn appends_to_a_deleted_segment_are_not_acknowledged() {
    let fs = SimFs::new();
    let log = open(&fs, &patient()).unwrap();
    append(&log, 0..1).await;
    fs.erase(&segments(&fs)[0]);
    let refused = log.append(Events, vec![record(1)]).await;
    assert!(matches!(refused, Err(LogError::Unavailable(_))));
    assert!(log.metrics().refuses_writes.is_some());
}

#[tokio::test]
async fn a_read_error_is_no_loss_until_it_stays() {
    let fs = SimFs::new();
    let mut config = patient();
    config.segment_bytes = 1 << 20;
    let log = open(&fs, &config).unwrap();
    append(&log, 0..20).await;
    let segment = segments(&fs).remove(0);
    fs.break_block(&segment, 8192);
    // What comes before it is delivered.
    let batch = log.read(Events, 0, None, 1 << 20).await;
    assert!(matches!(batch, Err(LogError::Io(_))));
    assert!(matches!(lost(&log, 0, 20).await, Err(LogError::Io(_))));
    assert_eq!(log.metrics().streams[0].lost_records, 0);
    fs.heal();
    assert_eq!(lost(&log, 0, 20).await.unwrap(), [0; 0]);
    drop(log);

    config.read_patience = Duration::from_millis(100);
    let log = open(&fs, &config).unwrap();
    fs.break_block(&segment, 8192);
    lost(&log, 0, 20).await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(120)).await;
    // Only what is in that block.
    let gone = lost(&log, 0, 20).await.unwrap();
    assert!((4..=6).contains(&gone.len()), "{gone:?}");
}

#[tokio::test]
async fn a_missing_file_is_no_loss_until_it_stays_away() {
    let fs = SimFs::new();
    let mut config = patient();
    let log = open(&fs, &config).unwrap();
    for n in 0..8 {
        append(&log, n..n + 1).await;
    }
    let path = format!("{ROOT}/{}", segments(&fs)[0]);
    fs.relocate(&path, "/x");
    assert!(matches!(lost(&log, 0, 8).await, Err(LogError::Io(_))));
    fs.relocate("/x", &path);
    assert_eq!(lost(&log, 0, 8).await.unwrap(), [0; 0]);
    drop(log);
    config.read_patience = Duration::ZERO;
    let log = open(&fs, &config).unwrap();
    fs.relocate(&path, "/x");
    assert_eq!(lost(&log, 0, 8).await.unwrap(), [0, 1, 2]);
}

/// Acknowledged records that cannot be read while the log is opened are neither cut
/// nor replaced, whatever block it is.
#[tokio::test]
async fn a_read_error_at_the_start_costs_nothing() {
    let mut config = patient();
    config.segment_bytes = 1 << 20;
    for stale in [false, true] {
        for block in 0..6 {
            let fs = SimFs::new();
            let log = open(&fs, &config).unwrap();
            append(&log, 0..2).await;
            let end = fs.contents("events/end");
            append(&log, 2..20).await;
            drop(log);
            if stale {
                // It is synced up to a second later.
                fs.edit("events/end", |file| *file = end);
            }
            fs.break_block(&segments(&fs)[0], block * 4096);
            let log = open(&fs, &config).unwrap();
            fs.heal();
            assert_eq!(lost(&log, 0, 20).await.unwrap(), [0; 0], "block {block}");
            let next = log.append(Events, vec![record(0)]).await.unwrap();
            assert!(next >= 20, "block {block}: {next}");
            drop(log);
            let log = open(&fs, &config).unwrap();
            assert_eq!(lost(&log, 0, 20).await.unwrap(), [0; 0], "block {block}");
        }
    }
}

/// The damaged slot can have been the newer one, so the other says too little.
#[tokio::test]
async fn half_an_end_file_is_not_trusted() {
    let mut config = patient();
    config.segment_bytes = 1 << 20;
    for slot in [0, 4096] {
        let fs = SimFs::new();
        let log = open(&fs, &config).unwrap();
        for n in 0..5 {
            append(&log, n..n + 1).await;
        }
        let end = fs.contents("events/end");
        drop(log);
        fs.edit("events/end", |file| {
            *file = end;
            file[slot + 9] ^= 1;
        });
        fs.edit(&segments(&fs)[0], |file| {
            let last = file.len() - 1;
            file[last] ^= 1;
        });
        let log = open(&fs, &config).unwrap();
        assert_eq!(lost(&log, 0, 5).await.unwrap(), [4]);
        let next = log.append(Events, vec![record(0)]).await.unwrap();
        assert!(next >= 5, "{next}");
    }
}

/// As a backup makes one: `cp -al`.
fn link_all(fs: &SimFs, to: &str) {
    fs.create_dir(Path::new(to)).unwrap();
    for name in ["streams", "id"] {
        fs.link(name, &format!("{to}/{name}"));
    }
    for stream in ["events", "replay"] {
        fs.create_dir(Path::new(&format!("{to}/{stream}"))).unwrap();
        for name in fs.names(stream) {
            let path = format!("{stream}/{name}");
            fs.link(&path, &format!("{to}/{path}"));
        }
    }
}

#[tokio::test]
async fn opening_a_hard_linked_copy_does_not_touch_the_log() {
    let fs = SimFs::new();
    let mut config = patient();
    config.segment_bytes = 1 << 20;
    let log = open(&fs, &config).unwrap();
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    append(&log, 0..5).await;
    link_all(&fs, "/copy");
    log.commit(Events, Ingest, 1).await.unwrap();
    append(&log, 5..9).await;
    let files = |fs: &SimFs| {
        let paths = ["events/positions", "events/end"].map(str::to_owned);
        let paths = paths.into_iter().chain(segments(fs));
        paths.map(|path| fs.contents(&path)).collect::<Vec<_>>()
    };
    // As if the copy was opened in the middle of a write.
    let segment = segments(&fs).remove(0);
    let whole = fs.contents(&segment);
    fs.edit(&segment, |file| file.truncate(whole.len() - 100));
    let before = files(&fs);

    let mut copied = config.clone();
    copied.dir = "/copy".into();
    fs.set_capacity(Some(fs.used()));
    let error = open(&fs, &copied).err().unwrap();
    assert!(error.to_string().contains("hard link"), "{error}");
    fs.set_capacity(None);
    let copy = open(&fs, &copied).unwrap();
    copy.append(Events, vec![Bytes::from("other")])
        .await
        .unwrap();
    copy.commit(Events, Ingest, 3).await.unwrap();
    drop(copy);
    assert_eq!(files(&fs), before);

    fs.edit(&segment, |file| *file = whole);
    append(&log, 9..10).await;
    log.commit(Events, Ingest, 2).await.unwrap();
    assert_eq!(lost(&log, 0, 10).await.unwrap(), [0; 0]);
    drop(log);
    let log = open(&fs, &config).unwrap();
    assert_eq!(lost(&log, 0, 10).await.unwrap(), [0; 0]);
    assert_eq!(log.position(Events, Ingest).await.unwrap().committed, 2);
}

#[tokio::test]
async fn a_segment_that_comes_back_is_read() {
    let fs = SimFs::new();
    let log = open(&fs, &patient()).unwrap();
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    for n in 0..9 {
        append(&log, n..n + 1).await;
    }
    log.commit(Events, Ingest, 1).await.unwrap();
    drop(log);
    let path = format!("{ROOT}/{}", segments(&fs)[0]);
    fs.relocate(&path, "/x");
    let log = open(&fs, &patient()).unwrap();
    assert_eq!(lost(&log, 1, 9).await.unwrap(), [1, 2]);
    log.reset(Events, Ingest, Start::At(1)).await.unwrap();
    drop(log);
    fs.relocate("/x", &path);
    let log = open(&fs, &patient()).unwrap();
    assert_eq!(lost(&log, 1, 9).await.unwrap(), [0; 0]);
}
