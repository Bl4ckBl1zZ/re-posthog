//! Limits, retention, warnings and metrics.

use std::time::Duration;

use app_core::log::{Consumer, DurableLog, Entry, LogError, Start, Stream};
use bytes::Bytes;

use super::super::record::{HEADER, Header};
use super::super::{Config, DiskLog, Level};
use super::model::{open, small};
use super::sim::{Fault, Held, Op, SimFs};
use Consumer::{Ingest, Mirror};
use Stream::{Events, Replay};

const KB: usize = 1024;

fn limited(change: impl FnOnce(&mut super::super::Limits)) -> Config {
    let mut config = small();
    config.segment_bytes = 20 * KB as u64;
    change(&mut config.streams[0].1);
    config
}

async fn append(log: &DiskLog, stream: Stream, size: usize) -> Result<u64, LogError> {
    log.append(stream, vec![Bytes::from(vec![7; size])]).await
}

/// Appends until the log is full, and returns how often it worked.
async fn fill(log: &DiskLog) -> usize {
    for n in 0..10_000 {
        match append(log, Events, 4 * KB).await {
            Ok(_) => {}
            Err(LogError::Full) => return n,
            Err(error) => panic!("{error}"),
        }
    }
    panic!("never full")
}

/// Commits everything.
async fn drain(log: &DiskLog, consumer: Consumer) {
    let end = log.bounds(Events).await.unwrap().end;
    log.prepare(Events, consumer, end).await.unwrap();
    log.commit(Events, consumer, end).await.unwrap();
}

#[tokio::test]
async fn a_full_log_works_again_after_draining() {
    let config = limited(|limits| limits.max_bytes = 200 * KB as u64);
    let fs = SimFs::new();
    let mut log = open(&fs, &config).unwrap();
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    log.register(Events, Mirror, Start::Oldest).await.unwrap();
    for _ in 0..3 {
        assert_eq!(fill(&log).await, 200 * KB / (4 * KB + HEADER));
        assert_eq!(log.metrics().streams[0].level, Level::Full);
        append(&log, Replay, KB).await.unwrap();
        drain(&log, Ingest).await;
        let result = append(&log, Events, 4 * KB).await;
        assert!(matches!(result, Err(LogError::Full)), "the mirror needs it");
        // Also when it was full at the start.
        drop(log);
        log = open(&fs, &config).unwrap();
        drain(&log, Mirror).await;
        assert_eq!(log.metrics().streams[0].level, Level::Ok);
    }
    log.position(Events, Ingest).await.unwrap();
    assert!(fs.used() < 300 * KB as u64);
}

/// An append that needs the space of a segment waits while that is being deleted.
#[tokio::test(flavor = "multi_thread")]
async fn space_that_is_being_freed_counts() {
    let mut config = limited(|limits| limits.max_bytes = 200 * KB as u64);
    config.segment_bytes = 150 * KB as u64;
    let fs = SimFs::new();
    let log = std::sync::Arc::new(open(&fs, &config).unwrap());
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    fill(&log).await;
    assert_eq!(log.metrics().streams[0].segments, 2);
    fs.hold(Held::Remove, ".seg");
    // The first segment has 37 records.
    log.commit(Events, Ingest, 37).await.unwrap();
    fs.wait_for_held();
    let waiting = tokio::spawn({
        let log = std::sync::Arc::clone(&log);
        async move { append(&log, Events, 4 * KB).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    fs.release();
    waiting.await.unwrap().unwrap();
}

/// Two full segments of 37 records and the current one, and no room.
async fn full_log(fs: &SimFs, retention: Duration) -> std::sync::Arc<DiskLog> {
    let mut config = limited(|limits| {
        limits.max_bytes = 330 * KB as u64;
        limits.retention = retention;
    });
    config.segment_bytes = 150 * KB as u64;
    let log = std::sync::Arc::new(open(fs, &config).unwrap());
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    fill(&log).await;
    assert_eq!(log.metrics().streams[0].segments, 3);
    log
}

/// While a new position is not durable, the old one can still come back.
#[tokio::test(flavor = "multi_thread")]
async fn space_is_not_freed_for_a_position_that_is_not_durable() {
    let hour = Duration::from_secs(3600);
    for (retention, back) in [(Duration::ZERO, false), (hour, true)] {
        let fs = SimFs::new();
        let log = full_log(&fs, retention).await;
        if back {
            log.commit(Events, Ingest, 74).await.unwrap();
        }
        fs.hold(Held::Sync, "positions");
        let change = tokio::spawn({
            let log = std::sync::Arc::clone(&log);
            async move {
                if back {
                    log.reset(Events, Ingest, Start::At(0)).await.map(|_| ())
                } else {
                    log.commit(Events, Ingest, 74).await
                }
            }
        });
        fs.wait_for_held();
        let result = append(&log, Events, 4 * KB).await;
        assert!(matches!(result, Err(LogError::Full)), "{back}: {result:?}");
        assert_eq!(log.bounds(Events).await.unwrap().start, 0);
        fs.release();
        change.await.unwrap().unwrap();
    }
}

/// Otherwise a crash could leave a gap. The writer needs the space of two segments
/// while the first one is being removed, or while that is not durable yet.
#[tokio::test(flavor = "multi_thread")]
async fn segments_are_deleted_in_order() {
    for removed in [false, true] {
        let fs = SimFs::new();
        let log = full_log(&fs, Duration::ZERO).await;
        let segments = || {
            let names = fs.names("events").into_iter();
            names.filter(|n| n.ends_with(".seg")).collect::<Vec<_>>()
        };
        let before = segments();
        fs.hold(Held::Remove, &before[0]);
        log.commit(Events, Ingest, 74).await.unwrap();
        fs.wait_for_held();
        if removed {
            fs.hold(Held::Sync, "events");
            while segments().contains(&before[0]) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            fs.wait_for_held();
        }
        let waiting = tokio::spawn({
            let log = std::sync::Arc::clone(&log);
            async move { append(&log, Events, 200 * KB).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(segments(), before[usize::from(removed)..]);
        fs.release();
        waiting.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn deletions_that_a_crash_undoes_leave_no_gap() {
    for seed in 0..40 {
        let fs = SimFs::new();
        let mut config = limited(|_| {});
        let log = open(&fs, &config).unwrap();
        log.register(Events, Ingest, Start::Oldest).await.unwrap();
        for _ in 0..40 {
            append(&log, Events, 4 * KB).await.unwrap();
        }
        fs.set_rng(super::sim::Rng::new(seed));
        // During one of the deletions.
        fs.fail(seed % 8, Some(Op::SyncDir), Fault::PowerOff);
        log.commit(Events, Ingest, 36).await.unwrap();
        let _ = log.position(Events, Ingest).await;
        drop(log);
        fs.crash(Some(super::sim::Rng::new(seed)));
        config.streams[0].1.retention = Duration::from_secs(3600);
        let log = open(&fs, &config).unwrap();
        let mut bounds = log.bounds(Events).await.unwrap();
        while bounds.start < bounds.end {
            let batch = log.read(Events, bounds.start, None, 1 << 20).await.unwrap();
            let intact = |entry: &Entry| matches!(entry, Entry::Record(_));
            assert!(batch.entries.iter().all(intact), "seed {seed}");
            bounds.start = batch.next;
        }
    }
}

/// The caller asked in time, but nobody needs the records any more.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_that_meets_a_deletion_reports_no_loss() {
    let fs = SimFs::new();
    let log = full_log(&fs, Duration::ZERO).await;
    fs.hold(Held::Open, ".seg");
    let read = tokio::spawn({
        let log = std::sync::Arc::clone(&log);
        async move { log.read(Events, 0, None, KB).await }
    });
    fs.wait_for_held();
    log.commit(Events, Ingest, 37).await.unwrap();
    log.position(Events, Ingest).await.unwrap();
    fs.release();
    let result = read.await.unwrap();
    assert!(matches!(result, Err(LogError::OutOfRange { .. })));
    assert_eq!(log.metrics().streams[0].lost_records, 0);
}

#[tokio::test]
async fn failing_files_show_in_the_metrics_and_are_tried_again() {
    let fs = SimFs::new();
    let config = limited(|_| {});
    let log = open(&fs, &config).unwrap();
    let metrics = || log.metrics().streams.remove(0);
    fs.fail(0, Some(Op::Create), Fault::Eio);
    append(&log, Events, KB).await.unwrap_err();
    assert_eq!(metrics().failed_appends, 1);
    assert!(metrics().problems[0].contains("cannot create"));
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    for _ in 0..30 {
        append(&log, Events, 4 * KB).await.unwrap();
    }
    assert_eq!(metrics().problems, [""; 0]);
    fs.fail(0, Some(Op::Write), Fault::Eio);
    append(&log, Events, KB).await.unwrap_err();
    assert_eq!(metrics().failed_appends, 2);
    assert!(metrics().problems[0].contains("cannot write"));
    append(&log, Events, KB).await.unwrap();
    assert_eq!(metrics().problems, [""; 0]);

    let size = metrics().size_bytes;
    let files = fs.names("events").len();
    fs.fail(0, Some(Op::Remove), Fault::Eio);
    log.commit(Events, Ingest, 20).await.unwrap();
    while metrics().failed_deletes == 0 {
        tokio::task::yield_now().await;
    }
    assert!(metrics().problems[0].contains("cannot delete"));
    assert_eq!(metrics().size_bytes, size, "the file still needs space");
    assert_eq!(fs.names("events").len(), files);
    for _ in 0..2 {
        log.position(Events, Ingest).await.unwrap();
    }
    assert_eq!(metrics().problems, [""; 0]);
    assert_eq!(fs.names("events").len(), files - 5);
}

#[tokio::test]
async fn a_refused_append_shows_as_full() {
    // Some file systems are full although they report free space.
    let fs = SimFs::new();
    let log = open(&fs, &limited(|_| {})).unwrap();
    append(&log, Events, KB).await.unwrap();
    fs.fail(0, Some(Op::Write), Fault::ShortThenFull);
    append(&log, Events, KB).await.unwrap_err();
    assert_eq!(log.metrics().streams[0].level, Level::Full);
    append(&log, Events, KB).await.unwrap();
    assert_eq!(log.metrics().streams[0].level, Level::Ok);
}

/// Changes the time in the first header of every segment.
fn set_clock(fs: &SimFs, time: u64) {
    for name in fs.names("events") {
        let Some((_, marker)) = super::super::stream::parse_segment_name(&name) else {
            continue;
        };
        fs.edit(&format!("events/{name}"), |file| {
            let mut header = Header::decode(marker, &file[..HEADER]).unwrap();
            header.time = time;
            file[..HEADER].copy_from_slice(&header.encode(marker));
        });
    }
}

#[tokio::test]
async fn retention_does_not_depend_on_the_clock() {
    for time in [0, 1000, u64::MAX] {
        let config = limited(|limits| limits.retention = Duration::from_secs(48 * 3600));
        let fs = SimFs::new();
        let log = open(&fs, &config).unwrap();
        log.register(Events, Ingest, Start::Oldest).await.unwrap();
        for _ in 0..20 {
            append(&log, Events, 4 * KB).await.unwrap();
        }
        drop(log);
        set_clock(&fs, time);
        let log = open(&fs, &config).unwrap();
        drain(&log, Ingest).await;
        log.position(Events, Ingest).await.unwrap();
        assert_eq!(log.bounds(Events).await.unwrap(), 0..20);
    }
}

#[tokio::test]
async fn retention_goes_on_after_a_restart() {
    let config = limited(|limits| limits.retention = Duration::from_millis(600));
    let fs = SimFs::new();
    let log = open(&fs, &config).unwrap();
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    for _ in 0..20 {
        append(&log, Events, 4 * KB).await.unwrap();
    }
    drain(&log, Ingest).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    drop(log);
    let log = open(&fs, &config).unwrap();
    log.position(Events, Ingest).await.unwrap();
    assert_eq!(log.bounds(Events).await.unwrap(), 0..20, "too early");
    tokio::time::sleep(Duration::from_millis(400)).await;
    log.position(Events, Ingest).await.unwrap();
    log.position(Events, Ingest).await.unwrap();
    // The last segment counts from the restart, or a little before.
    assert!(log.bounds(Events).await.unwrap().start >= 16);
}

#[tokio::test]
async fn a_full_disk_stops_only_appends() {
    let config = limited(|_| {});
    let fs = SimFs::new();
    let log = open(&fs, &config).unwrap();
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    fs.set_capacity(Some(fs.used() + 150 * KB as u64));
    let count = fill(&log).await;
    assert!(count > 25);
    // Something else takes the rest.
    fs.set_capacity(Some(0));
    drop(log);
    let log = open(&fs, &config).unwrap();
    let end = log.bounds(Events).await.unwrap().end;
    assert_eq!(end, count as u64);
    log.register(Replay, Mirror, Start::End).await.unwrap();
    log.prepare(Events, Ingest, end / 2).await.unwrap();
    log.commit(Events, Ingest, end / 2).await.unwrap();
    log.read(Events, end / 2, None, KB).await.unwrap();
    drain(&log, Ingest).await;
    log.unregister(Replay, Mirror).await.unwrap();
    assert!(matches!(
        append(&log, Events, KB).await,
        Err(LogError::Full)
    ));
    fs.set_capacity(None);
    append(&log, Events, KB).await.unwrap();
}

#[tokio::test]
async fn keeps_disk_space_free() {
    let config = limited(|limits| limits.min_free_bytes = 100 * KB as u64);
    let fs = SimFs::new();
    let log = open(&fs, &config).unwrap();
    let capacity = fs.used() + 200 * KB as u64;
    fs.set_capacity(Some(capacity));
    fill(&log).await;
    let free = (capacity - fs.used()) / KB as u64;
    assert!((96..110).contains(&free), "{free} KB");
    // The other stream has a lower limit, so it can go on.
    append(&log, Replay, 50 * KB).await.unwrap();
}

#[tokio::test]
async fn warns_before_it_is_full() {
    let config = limited(|limits| limits.max_bytes = 2000 * KB as u64);
    let fs = SimFs::new();
    let log = open(&fs, &config).unwrap();
    let mut levels = Vec::new();
    while append(&log, Events, 20 * KB).await.is_ok() {
        let metrics = &log.metrics().streams[0];
        levels.push((metrics.level, metrics.size_bytes / 20_000));
    }
    assert!(levels.is_sorted_by_key(|level| level.0));
    levels.dedup_by_key(|level| level.0);
    let start = |level| levels.iter().find(|l| l.0 == level).unwrap().1;
    assert!((49..53).contains(&start(Level::Warning)), "{levels:?}");
    assert!((80..84).contains(&start(Level::Critical)), "{levels:?}");
    assert!(start(Level::Full) >= 98, "{levels:?}");
}

#[tokio::test]
async fn keeps_consumed_records_until_space_is_needed() {
    let hour = Duration::from_secs(3600);
    let config = limited(|limits| {
        limits.max_bytes = 200 * KB as u64;
        limits.retention = hour;
    });
    let fs = SimFs::new();
    let log = open(&fs, &config).unwrap();
    for _ in 0..40 {
        append(&log, Events, 4 * KB).await.unwrap();
    }
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    drain(&log, Ingest).await;
    assert_eq!(log.bounds(Events).await.unwrap().start, 0);
    let metrics = &log.metrics().streams[0];
    assert!(metrics.consumed_bytes > 100 * KB as u64);
    assert_eq!(metrics.level, Level::Ok, "it can be deleted at any time");
    // ClickHouse was restored from a backup, so process everything again.
    log.reset(Events, Ingest, Start::Oldest).await.unwrap();
    drain(&log, Ingest).await;
    for _ in 0..100 {
        append(&log, Events, 4 * KB).await.unwrap();
        drain(&log, Ingest).await;
    }
    let metrics = &log.metrics().streams[0];
    assert!(metrics.first > 0);
    assert!(metrics.deleted_early > 0);
    assert!(metrics.size_bytes > 150 * KB as u64, "no more than needed");
}

#[tokio::test]
async fn deletes_after_the_retention() {
    let config = limited(|limits| limits.retention = Duration::from_millis(300));
    let fs = SimFs::new();
    let log = open(&fs, &config).unwrap();
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    for _ in 0..40 {
        append(&log, Events, 4 * KB).await.unwrap();
    }
    drain(&log, Ingest).await;
    assert_eq!(log.bounds(Events).await.unwrap().start, 0);
    tokio::time::sleep(Duration::from_millis(400)).await;
    log.position(Events, Ingest).await.unwrap();
    log.position(Events, Ingest).await.unwrap();
    let metrics = &log.metrics().streams[0];
    assert!(metrics.first > 30, "{metrics:?}");
    assert_eq!((metrics.segments, metrics.deleted_early), (1, 0));
}

#[tokio::test]
async fn nothing_is_deleted_without_consumers() {
    let config = limited(|limits| limits.max_bytes = 100 * KB as u64);
    let fs = SimFs::new();
    let log = open(&fs, &config).unwrap();
    fill(&log).await;
    drop(log);
    let log = open(&fs, &config).unwrap();
    assert!(matches!(
        append(&log, Events, 4 * KB).await,
        Err(LogError::Full)
    ));
    assert_eq!(log.bounds(Events).await.unwrap().start, 0);
}

#[tokio::test]
async fn a_new_segment_starts_after_some_time() {
    let mut config = limited(|_| {});
    config.segment_age = Duration::from_millis(50);
    let fs = SimFs::new();
    let log = open(&fs, &config).unwrap();
    append(&log, Events, 1).await.unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    append(&log, Events, 1).await.unwrap();
    assert_eq!(log.metrics().streams[0].segments, 2);
}

#[tokio::test]
async fn metrics_describe_the_log() {
    let fs = SimFs::new();
    let log = open(&fs, &limited(|_| {})).unwrap();
    log.register(Events, Ingest, Start::End).await.unwrap();
    let metrics = &log.metrics().streams[0];
    assert_eq!((metrics.oldest_record_age, metrics.end), (None, 0));
    assert_eq!(metrics.consumers[0].lag_age, None);
    for _ in 0..4 {
        append(&log, Events, 100).await.unwrap();
    }
    log.commit(Events, Ingest, 1).await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    let metrics = &log.metrics().streams[0];
    assert_eq!(metrics.size_bytes, 4 * (100 + HEADER as u64));
    assert_eq!(
        (metrics.appended_records, metrics.appended_bytes),
        (4, metrics.size_bytes)
    );
    assert_eq!((metrics.first, metrics.end, metrics.fsync.count), (0, 4, 4));
    assert!(metrics.oldest_record_age.unwrap() >= Duration::from_millis(30));
    let consumer = &metrics.consumers[0];
    assert_eq!(
        (consumer.name.as_str(), consumer.lag_records),
        ("ingest", 3)
    );
    assert!(consumer.lag_age.unwrap() >= Duration::from_millis(30));
}
