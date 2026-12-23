use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::log::{
    Batch, Consumer, DurableLog, Entry, LogError, MAX_RECORD_BYTES, Offset, Position,
    RECORD_OVERHEAD, Start, Stream,
};
use Consumer::{Ingest, Mirror};
use Stream::{Events, Replay};

const PATIENCE: Duration = Duration::from_secs(20);

/// Checks what every [`DurableLog`] must do. `open` opens the same storage each
/// time; it is empty at first, and the previous log is always dropped before.
///
/// A disk log also needs its own tests for what this cannot cause: power loss,
/// failed fsyncs, torn and corrupt records, a full disk, and two new logs that
/// must have different ids.
///
/// # Panics
/// Panics if the log breaks the contract.
pub async fn check_log_contract<L, F>(open: impl Fn() -> F)
where
    L: DurableLog + 'static,
    F: Future<Output = Result<L, LogError>>,
{
    let log = open().await.unwrap();
    let id = log.log_id().to_owned();
    append_and_read(&log).await;
    positions(&log).await;
    drop(log);

    let log = open().await.unwrap();
    assert_eq!(log.log_id(), id, "the id is kept");
    after_reopening(&log).await;
    drop(log);

    let log = open().await.unwrap();
    offsets_are_never_reused(&log).await;
    drop(log);

    let log = Arc::new(open().await.unwrap());
    concurrent_appends(&log).await;
    waiting(&log).await;
}

fn payloads(batch: &Batch) -> Vec<(Offset, &[u8])> {
    let records = batch.entries.iter().map(|entry| match entry {
        Entry::Record(record) => (record.offset, &record.payload[..]),
        Entry::Lost { offsets, reason } => panic!("lost {offsets:?}: {reason}"),
    });
    records.collect()
}

async fn append_and_read(log: &dyn DurableLog) {
    let empty = log.read(Events, 0, None, 1000).await.unwrap();
    assert_eq!((empty.entries.len(), empty.next), (0, 0));
    assert_eq!(log.append(Events, vec![]).await.unwrap(), 0);
    let ab = vec![Bytes::from("aa"), Bytes::from("")];
    assert_eq!(log.append(Events, ab).await.unwrap(), 0);
    let c = vec![Bytes::from("cc")];
    assert_eq!(log.append(Events, c.clone()).await.unwrap(), 2);
    assert_eq!(log.append(Events, vec![]).await.unwrap(), 3);
    assert_eq!(log.append(Replay, c).await.unwrap(), 0, "own offsets");
    assert_eq!(log.bounds(Events).await.unwrap(), 0..3);

    let all = log.read(Events, 0, None, 1000).await.unwrap();
    let expected: [(Offset, &[u8]); 3] = [(0, b"aa"), (1, b""), (2, b"cc")];
    assert_eq!((payloads(&all), all.next), (expected.to_vec(), 3));
    let bounded = log.read(Events, 0, Some(2), 1000).await.unwrap();
    assert_eq!((payloads(&bounded).len(), bounded.next), (2, 2));
    let small = log.read(Events, 1, None, 1).await.unwrap();
    assert_eq!((payloads(&small).len(), small.next), (1, 2), "at least one");
    let limited = log.read(Events, 0, None, 2 * RECORD_OVERHEAD + 2).await;
    assert_eq!(limited.unwrap().next, 2, "the overhead counts");
    let at_end = log.read(Events, 3, None, 1000).await.unwrap();
    assert_eq!((at_end.entries.len(), at_end.next), (0, 3));
    let beyond = log.read(Events, 4, None, 1000).await;
    assert!(matches!(beyond, Err(LogError::OutOfRange { .. })));

    let huge = Bytes::from(vec![0; MAX_RECORD_BYTES + 1]);
    let refused = log.append(Events, vec![huge]).await;
    assert!(matches!(refused, Err(LogError::TooLarge { .. })));
}

async fn positions(log: &dyn DurableLog) {
    let missing = log.position(Events, Ingest).await;
    assert!(matches!(missing, Err(LogError::NotRegistered)));
    let missing = log.commit(Events, Ingest, 1).await;
    assert!(matches!(missing, Err(LogError::NotRegistered)));

    let at = |committed, prepared| Position {
        committed,
        prepared,
    };
    let ingest = log.register(Events, Ingest, Start::Oldest).await.unwrap();
    assert_eq!(ingest, at(0, None));
    let mirror = log.register(Events, Mirror, Start::End).await.unwrap();
    assert_eq!(mirror, at(3, None));
    let other = log.position(Replay, Ingest).await;
    assert!(matches!(other, Err(LogError::NotRegistered)), "per stream");
    let replay = log.register(Replay, Mirror, Start::End).await.unwrap();
    assert_eq!(replay, at(1, None));
    log.reset(Replay, Mirror, Start::At(0)).await.unwrap();
    let outside = log.reset(Replay, Mirror, Start::At(2)).await;
    assert!(matches!(outside, Err(LogError::OutOfRange { .. })));
    log.commit(Events, Ingest, 1).await.unwrap();
    let again = log.register(Events, Ingest, Start::End).await.unwrap();
    assert_eq!(again, at(1, None), "registering again keeps the position");

    for bad in [0, 1, 4] {
        let result = log.prepare(Events, Ingest, bad).await;
        assert!(
            matches!(result, Err(LogError::InvalidPosition { .. })),
            "{bad}"
        );
    }
    let token = log.prepare(Events, Ingest, 2).await.unwrap();
    assert_token(&token, log.log_id(), "events:ingest:1-2");
    for _ in 0..2 {
        let prepared = log.prepare(Events, Ingest, 2).await.unwrap();
        assert_eq!(prepared, token, "the same token each time");
    }
    for bad in [1, 3] {
        let prepare = log.prepare(Events, Ingest, bad).await;
        assert!(
            matches!(prepare, Err(LogError::InvalidPosition { .. })),
            "{bad}"
        );
        let commit = log.commit(Events, Ingest, bad).await;
        assert!(
            matches!(commit, Err(LogError::InvalidPosition { .. })),
            "{bad}"
        );
    }
    assert_eq!(log.position(Events, Ingest).await.unwrap(), at(1, Some(2)));
}

/// There can be something between the id and the rest.
pub fn assert_token(token: &str, id: &str, rest: &str) {
    let end = format!(":{rest}");
    assert!(token.starts_with(id) && token.ends_with(&end), "{token}");
}

async fn after_reopening(log: &dyn DurableLog) {
    let position = log.position(Events, Ingest).await.unwrap();
    let interrupted = Position {
        committed: 1,
        prepared: Some(2),
    };
    assert_eq!(position, interrupted, "the prepared batch is known");
    let at = |committed| Position {
        committed,
        prepared: None,
    };
    let mirror = log.position(Events, Mirror).await.unwrap();
    assert_eq!(mirror, at(3), "register is durable");
    let moved = log.position(Replay, Mirror).await.unwrap();
    assert_eq!(moved, at(0), "reset is durable");
    let batch = log.read(Events, 1, Some(2), 1000).await.unwrap();
    assert_eq!(payloads(&batch), [(1, &b""[..])]);
    let token = log.prepare(Events, Ingest, 2).await.unwrap();
    assert_token(&token, log.log_id(), "events:ingest:1-2");
    log.commit(Events, Ingest, 2).await.unwrap();
    let rest = log.read(Events, 2, None, 1000).await.unwrap();
    assert_eq!(payloads(&rest), [(2, &b"cc"[..])]);
    let replay = log.read(Replay, 0, None, 1000).await.unwrap();
    assert_eq!(payloads(&replay), [(0, &b"cc"[..])]);

    log.unregister(Events, Mirror).await.unwrap();
    // Everything is done, so the log may delete all of it. This comes last: a
    // later write could make a lost commit durable by accident.
    log.commit(Events, Ingest, 3).await.unwrap();
}

async fn offsets_are_never_reused(log: &dyn DurableLog) {
    let bounds = log.bounds(Events).await.unwrap();
    assert_eq!(bounds.end, 3, "deleted records keep their offsets");
    let done = Position {
        committed: 3,
        prepared: None,
    };
    assert_eq!(log.position(Events, Ingest).await.unwrap(), done);
    let missing = log.position(Events, Mirror).await;
    assert!(matches!(missing, Err(LogError::NotRegistered)));
    if bounds.start > 0 {
        let deleted = log.read(Events, 0, None, 1000).await;
        assert!(matches!(deleted, Err(LogError::OutOfRange { .. })));
    }
    let d = vec![Bytes::from("dd")];
    assert_eq!(log.append(Events, d).await.unwrap(), 3);
    let batch = log.read(Events, 3, None, 1000).await.unwrap();
    assert_eq!(payloads(&batch), [(3, &b"dd"[..])]);
}

/// Many callers at once, and some that give up. Nobody hangs, and the records of
/// one call stay together.
async fn concurrent_appends<L: DurableLog + 'static>(log: &Arc<L>) {
    let mut callers = JoinSet::new();
    for caller in 0..40_u8 {
        let log = Arc::clone(log);
        callers.spawn(async move {
            let records: Vec<_> = (0..3).map(|n| Bytes::from(vec![caller, n])).collect();
            if caller % 4 == 0 {
                tokio::select! {
                    biased;
                    _ = log.append(Events, records) => {}
                    () = std::future::ready(()) => {}
                }
                return;
            }
            let first = log.append(Events, records.clone()).await.unwrap();
            let batch = log
                .read(Events, first, Some(first + 3), 1000)
                .await
                .unwrap();
            let stored: Vec<_> = payloads(&batch)
                .into_iter()
                .map(|(_, p)| p.to_vec())
                .collect();
            assert_eq!(stored, records, "contiguous and readable after the append");
        });
    }
    let all = async {
        while let Some(result) = callers.join_next().await {
            result.unwrap()
        }
    };
    timeout(PATIENCE, all)
        .await
        .expect("an append never finished");
}

async fn waiting<L: DurableLog + 'static>(log: &Arc<L>) {
    // An append that was given up may still finish, so use the quiet stream.
    let end = log.bounds(Replay).await.unwrap().end;
    let past = log.wait_for(Replay, end - 1);
    timeout(PATIENCE, past)
        .await
        .expect("already there")
        .unwrap();
    let wait = |offset| {
        let log = Arc::clone(log);
        tokio::spawn(async move {
            log.wait_for(Replay, offset).await.unwrap();
            let batch = log.read(Replay, offset, None, 1000).await.unwrap();
            assert_eq!(batch.next, offset + 1, "readable after the wake-up");
        })
    };
    let waiters = [wait(end), wait(end)];
    tokio::time::sleep(Duration::from_millis(20)).await;
    let early = waiters.iter().any(|waiter| waiter.is_finished());
    assert!(!early, "nothing to wait for yet");
    let largest = vec![Bytes::from(vec![0; MAX_RECORD_BYTES])];
    log.append(Replay, largest).await.unwrap();
    for waiter in waiters {
        let woken = timeout(PATIENCE, waiter).await;
        woken.expect("missed wake-up").unwrap();
    }
    // Appends that race with the start of a wait.
    for offset in end + 1..end + 50 {
        let waiter = wait(offset);
        tokio::task::yield_now().await;
        log.append(Replay, vec![Bytes::from("e")]).await.unwrap();
        let woken = timeout(PATIENCE, waiter).await;
        woken.expect("missed wake-up").unwrap();
    }
}
