//! Single calls that fail, and callers that give up.

use std::sync::Arc;
use std::time::Duration;

use app_core::log::{Consumer, DurableLog, LogError, Start, Stream};
use bytes::Bytes;
use tokio::time::timeout;

use super::super::DiskLog;
use super::super::record::HEADER;
use super::model::{Model, open, small};
use super::sim::{Fault, Held, Op, SimFs};
use Consumer::Ingest;
use Stream::{Events, Replay};

async fn append(log: &DiskLog, text: &'static str) -> Result<u64, LogError> {
    log.append(Events, vec![Bytes::from(text)]).await
}

async fn wait_for_queue(log: &DiskLog, bytes: u64) {
    while log.metrics().streams[0].queued_bytes < bytes {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn a_failed_sync_stops_writes_until_a_restart() {
    // A segment, the directory of a new segment, and the positions.
    for (op, skip) in [
        (Op::Sync, 0),
        (Op::SyncDir, 0),
        (Op::Sync, 1),
        (Op::Sync, 2),
    ] {
        let fs = SimFs::new();
        let config = small();
        let mut model = Model::default();
        let log = open(&fs, &config).unwrap();
        model
            .register(&log, Events, Ingest, Start::Oldest)
            .await
            .unwrap();
        fs.fail(skip, Some(op), Fault::Eio);
        let first = model.append(&log, Events, &[vec![5]]).await;
        if skip == 0 {
            assert!(matches!(first, Err(LogError::Unavailable(_))), "{op:?}");
        } else {
            first.unwrap();
            let commit = model.advance(&log, Events, Ingest, 100, true).await;
            assert!(matches!(commit, Err(LogError::Io(_))));
        }
        for _ in 0..3 {
            for stream in [Events, Replay] {
                let result = model.append(&log, stream, &[vec![5]]).await;
                assert!(matches!(result, Err(LogError::Unavailable(_))), "{op:?}");
            }
        }
        assert!(log.metrics().refuses_writes.is_some());
        // Everything else works.
        model.check(&log).await.unwrap();
        model
            .advance(&log, Events, Ingest, 100, true)
            .await
            .unwrap();
        model
            .register(&log, Replay, Ingest, Start::End)
            .await
            .unwrap();
        drop(log);
        let log = open(&fs, &config).unwrap();
        model.check(&log).await.unwrap();
        // What recovery showed must be on disk, although the kernel had dropped it.
        drop(log);
        fs.crash(None);
        let log = open(&fs, &config).unwrap();
        model.check(&log).await.unwrap();
        model.append(&log, Events, &[vec![5]]).await.unwrap();
    }
}

/// A disk that goes away during a sync: the kernel can say that the sync worked, although
/// nothing was stored, and only the next write fails.
#[tokio::test]
async fn a_sync_counts_only_if_the_next_write_works() {
    let fs = SimFs::new();
    let log = open(&fs, &small()).unwrap();
    append(&log, "before").await.unwrap();
    fs.lie(true, true);
    // The records are written, the end file is not.
    fs.fail(1, Some(Op::Write), Fault::Eio);
    let result = append(&log, "gone").await;
    assert!(matches!(result, Err(LogError::Unavailable(_))));
    // The server sees this, ends, and starts again.
    assert!(log.failure().is_some());
    // Nobody can read what may be gone, and nothing more is acknowledged.
    assert_eq!(log.bounds(Events).await.unwrap(), 0..1);
    for stream in [Events, Replay] {
        let later = log.append(stream, vec![Bytes::from("later")]).await;
        assert!(matches!(later, Err(LogError::Unavailable(_))));
    }
    drop(log);
    fs.lie(false, false);
    fs.crash(None);
    let log = open(&fs, &small()).unwrap();
    assert_eq!(log.bounds(Events).await.unwrap(), 0..1);
    assert_eq!(append(&log, "sent again").await.unwrap(), 1);
}

#[tokio::test]
async fn a_failed_write_leaves_nothing_behind() {
    for fault in [Fault::Eio, Fault::ShortThenFull, Fault::Partial] {
        for op in [Op::Write, Op::Create] {
            let fs = SimFs::new();
            let log = open(&fs, &small()).unwrap();
            if op == Op::Write {
                append(&log, "before").await.unwrap();
            }
            let first = u64::from(op == Op::Write);
            fs.fail(0, Some(op), fault);
            let result = append(&log, "fails").await;
            match fault {
                Fault::ShortThenFull => assert!(matches!(result, Err(LogError::Full))),
                _ => assert!(matches!(result, Err(LogError::Io(_)))),
            }
            assert_eq!(log.bounds(Events).await.unwrap(), 0..first);
            assert_eq!(append(&log, "after").await.unwrap(), first);
            drop(log);
            fs.crash(None);
            let log = open(&fs, &small()).unwrap();
            let batch = log.read(Events, 0, None, 1000).await.unwrap();
            assert_eq!(batch.next, first + 1);
            assert!(!format!("{batch:?}").contains("fails"));
        }
    }
}

#[tokio::test]
async fn a_write_that_cannot_be_undone_stops_writes() {
    let fs = SimFs::new();
    let log = open(&fs, &small()).unwrap();
    append(&log, "before").await.unwrap();
    fs.fail(0, Some(Op::Write), Fault::ShortThenFull);
    fs.fail(0, Some(Op::SetLen), Fault::Eio);
    for _ in 0..2 {
        let result = append(&log, "fails").await;
        assert!(matches!(result, Err(LogError::Unavailable(_))));
    }
    drop(log);
    let log = open(&fs, &small()).unwrap();
    assert_eq!(log.bounds(Events).await.unwrap(), 0..1);
    assert_eq!(log.metrics().streams[0].lost_records, 0);
}

#[tokio::test]
async fn a_failed_change_never_happens_later() {
    // Each call of a change: write and sync of both copies.
    for skip in 0..4 {
        for fault in [Fault::Eio, Fault::ShortThenFull] {
            let fs = SimFs::new();
            let log = open(&fs, &small()).unwrap();
            log.append(Events, vec![Bytes::new(); 9]).await.unwrap();
            log.register(Events, Ingest, Start::Oldest).await.unwrap();
            log.prepare(Events, Ingest, 5).await.unwrap();
            fs.fail(skip, None, fault);
            log.commit(Events, Ingest, 5).await.unwrap_err();
            let told = log.position(Events, Ingest).await.unwrap();
            assert_eq!(log.bounds(Events).await.unwrap(), 0..9, "nothing deleted");
            fs.crash(None);
            drop(log);
            let log = open(&fs, &small()).unwrap();
            assert_eq!(log.position(Events, Ingest).await.unwrap(), told, "{skip}");
        }
    }
}

#[tokio::test]
async fn deleted_segments_never_come_back() {
    let fs = SimFs::new();
    let mut config = small();
    let mut model = Model::default();
    let log = open(&fs, &config).unwrap();
    model
        .register(&log, Events, Ingest, Start::Oldest)
        .await
        .unwrap();
    for _ in 0..4 {
        model.append(&log, Events, &[vec![2900]]).await.unwrap();
    }
    fs.fail(0, Some(Op::SyncDir), Fault::Eio);
    model.advance(&log, Events, Ingest, 50, true).await.unwrap();
    model.check(&log).await.unwrap();
    assert!(log.metrics().refuses_writes.is_some());
    drop(log);
    // The kernel shows the deletion, but the disk does not have it.
    let log = open(&fs, &config).unwrap();
    model.check(&log).await.unwrap();
    model.advance(&log, Events, Ingest, 50, true).await.unwrap();
    model.check(&log).await.unwrap();
    drop(log);
    fs.crash(None);
    // Otherwise it would be deleted again right away.
    config.streams[0].1.retention = Duration::from_secs(3600);
    let log = open(&fs, &config).unwrap();
    model.check(&log).await.unwrap();
}

/// The kernel shows a change whose sync failed, although it is not on disk. Once a
/// new process has told somebody about it, it must stay.
#[tokio::test]
async fn positions_shown_after_a_restart_are_durable() {
    for skip in 0..2 {
        let fs = SimFs::new();
        let log = open(&fs, &small()).unwrap();
        log.append(Events, vec![Bytes::new(); 9]).await.unwrap();
        log.register(Events, Ingest, Start::Oldest).await.unwrap();
        fs.fail(skip, Some(Op::Sync), Fault::Eio);
        log.prepare(Events, Ingest, 5).await.unwrap_err();
        drop(log);
        let log = open(&fs, &small()).unwrap();
        let told = log.position(Events, Ingest).await.unwrap();
        assert_eq!(told.prepared, Some(5));
        drop(log);
        fs.crash(None);
        let log = open(&fs, &small()).unwrap();
        assert_eq!(log.position(Events, Ingest).await.unwrap(), told);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn callers_share_syncs_and_may_give_up() {
    let fs = SimFs::new();
    let log = Arc::new(open(&fs, &small()).unwrap());
    fs.hold(Held::Sync, ".seg");
    let spawn = |text: &'static str| {
        let log = Arc::clone(&log);
        tokio::spawn(async move { append(&log, text).await })
    };
    let first = spawn("first");
    fs.wait_for_held();
    // Not durable yet, so nobody can see it.
    assert_eq!(log.bounds(Events).await.unwrap(), 0..0);
    let early = timeout(Duration::from_millis(20), log.wait_for(Events, 0)).await;
    assert!(early.is_err());
    // The other stream does not wait for this one.
    let events_only = fs.clone();
    events_only.hold(Held::Sync, "events/0");
    timeout(
        Duration::from_secs(9),
        log.append(Replay, vec![Bytes::from("r")]),
    )
    .await
    .unwrap()
    .unwrap();

    let mut waiting = Vec::new();
    for _ in 0..50 {
        waiting.push(spawn("many"));
    }
    wait_for_queue(&log, 51 * (HEADER as u64 + 4)).await;
    // The one being written, and some that are waiting.
    first.abort();
    for waiting in waiting.iter().step_by(5) {
        waiting.abort();
    }
    for waiting in waiting.iter_mut().step_by(5) {
        assert!(waiting.await.unwrap_err().is_cancelled());
    }
    fs.release();
    let mut offsets = Vec::new();
    for (n, waiting) in waiting.into_iter().enumerate() {
        if n % 5 != 0 {
            offsets.push(waiting.await.unwrap().unwrap());
        }
    }
    offsets.sort_unstable();
    // The first was already written. The others were not written for nothing.
    assert_eq!(offsets, (1..41).collect::<Vec<_>>());
    let metrics = log.metrics();
    assert_eq!(
        metrics.streams[0].fsync.count, 2,
        "one sync for all of them"
    );
    assert_eq!(metrics.streams[0].queued_bytes, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_queue_is_bounded() {
    let fs = SimFs::new();
    let mut config = small();
    config.queue_bytes = 1000;
    let log = Arc::new(open(&fs, &config).unwrap());
    // A large record is fine if nothing waits.
    let large = vec![Bytes::from(vec![1; 5000])];
    log.append(Events, large.clone()).await.unwrap();
    fs.hold(Held::Sync, ".seg");
    let first = tokio::spawn({
        let (log, large) = (Arc::clone(&log), large.clone());
        async move { log.append(Events, large).await }
    });
    fs.wait_for_held();
    let refused = append(&log, "no room to wait").await;
    assert!(matches!(refused, Err(LogError::Full)));
    fs.release();
    first.await.unwrap().unwrap();
    append(&log, "later").await.unwrap();
    assert_eq!(log.metrics().streams[0].rejected_appends, 1);
}

/// A call that was given up is done before a later one, never after it.
#[tokio::test(flavor = "multi_thread")]
async fn abandoned_changes_keep_their_order() {
    let fs = SimFs::new();
    let log = Arc::new(open(&fs, &small()).unwrap());
    log.append(Events, vec![Bytes::new(); 9]).await.unwrap();
    log.register(Events, Ingest, Start::Oldest).await.unwrap();
    fs.hold(Held::Sync, "positions");
    for end in [3, 6] {
        let late = log.commit(Events, Ingest, end);
        timeout(Duration::from_millis(5), late).await.unwrap_err();
    }
    let position = tokio::spawn({
        let log = Arc::clone(&log);
        async move { log.position(Events, Ingest).await }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!position.is_finished());
    fs.release();
    assert_eq!(position.await.unwrap().unwrap().committed, 6);
}

#[tokio::test]
async fn the_sync_of_the_end_file_counts_too() {
    let fs = SimFs::new();
    let log = open(&fs, &small()).unwrap();
    append(&log, "a").await.unwrap();
    // It is synced after a second without appends.
    fs.fail(0, Some(Op::Sync), Fault::Eio);
    tokio::time::sleep(Duration::from_millis(1300)).await;
    let result = append(&log, "b").await;
    assert!(matches!(result, Err(LogError::Unavailable(_))));
}

#[test]
fn stays_locked_until_the_last_write() {
    let fs = SimFs::new();
    let log = open(&fs, &small()).unwrap();
    fs.hold(Held::Sync, "events/end");
    let closing = std::thread::spawn(move || drop(log));
    fs.wait_for_held();
    assert!(open(&fs, &small()).is_err());
    fs.release();
    closing.join().unwrap();
    open(&fs, &small()).unwrap();
}

#[tokio::test]
async fn only_one_process_opens_a_log() {
    let fs = SimFs::new();
    let log = open(&fs, &small()).unwrap();
    let second = open(&fs, &small()).err().unwrap();
    assert!(second.to_string().contains("another process"));
    drop(log);
    open(&fs, &small()).unwrap();
}
