//! Power loss at every single call that changes the disk.

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use app_core::log::{DurableLog, LogError, Start, Stream};
use futures::FutureExt;

use super::super::DiskLog;
use super::model::{CONSUMERS, Model, open, small};
use super::sim::{Fault, Op, Rng, SimFs};
use Stream::{Events, Replay};

/// Uses everything: several segments, group commits, all position changes and
/// deletion.
async fn workload(log: &DiskLog, model: &mut Model) -> Result<(), LogError> {
    let [ingest, mirror] = CONSUMERS;
    model.append(log, Events, &[vec![10, 0, 700]]).await?;
    model.register(log, Events, ingest, Start::Oldest).await?;
    model
        .append(log, Events, &[vec![5], vec![900, 20], vec![1]])
        .await?;
    model.append(log, Replay, &[vec![5000]]).await?;
    model.register(log, Events, mirror, Start::End).await?;
    model.advance(log, Events, ingest, 50, false).await?;
    model
        .append(log, Events, &[vec![1200], vec![1200], vec![1200]])
        .await?;
    model.advance(log, Events, ingest, 0, true).await?;
    model.register(log, Replay, ingest, Start::Oldest).await?;
    model
        .append(log, Events, &[vec![1500], vec![1400, 3]])
        .await?;
    model.advance(log, Events, ingest, 100, false).await?;
    model.advance(log, Events, ingest, 0, true).await?;
    model.advance(log, Events, mirror, 60, true).await?;
    model.reset(log, Events, ingest, Start::Oldest).await?;
    model.append(log, Events, &[vec![40; 5]]).await?;
    model.unregister(log, Events, mirror).await?;
    model.advance(log, Events, ingest, 100, true).await?;
    model.advance(log, Replay, ingest, 100, true).await?;
    model
        .append(log, Replay, &[vec![10], vec![2900], vec![7]])
        .await?;
    model.append(log, Events, &[vec![30]]).await
}

/// Power goes off at call `at`, and again at call `again` of the recovery.
async fn crash_at(fs: &SimFs, at: u64, again: Option<u64>, seed: Option<u64>) -> bool {
    let config = small();
    let rng = |n: u64| seed.map(|seed| Rng::new(seed ^ (n << 32)));
    if let Some(rng) = rng(0) {
        fs.set_rng(rng);
    }
    fs.fail(at, None, Fault::PowerOff);
    let mut model = Model::default();
    if let Ok(log) = open(fs, &config) {
        model.id = Some(log.log_id().to_owned());
        let _ = workload(&log, &mut model).await;
    }
    let reached = fs.is_off();
    fs.crash(rng(1));
    if let Some(again) = again {
        fs.fail(again, None, Fault::PowerOff);
        drop(open(fs, &config));
        fs.crash(rng(2));
    }
    let log = open(fs, &config).unwrap();
    model.check(&log).await.unwrap();
    // It goes on as if nothing had happened, also after another crash.
    for stream in [Events, Replay] {
        model
            .append(&log, stream, &[vec![9], vec![2000]])
            .await
            .unwrap();
    }
    model.check(&log).await.unwrap();
    drop(log);
    fs.crash(None);
    let log = open(fs, &config).unwrap();
    model.check(&log).await.unwrap();
    reached
}

async fn every_call(again: impl Fn(u64) -> Option<u64>, seed: impl Fn(u64) -> Option<u64>) -> u64 {
    let mut at = 0;
    while crash_at(&SimFs::new(), at, again(at), seed(at)).await {
        at += 1;
    }
    at
}

#[tokio::test]
async fn nothing_unsynced_survives() {
    let calls = every_call(|_| None, |_| None).await;
    assert!(calls > 120, "the workload does too little: {calls}");
}

/// Runs the rounds on several threads.
fn rounds(count: u64, round: impl AsyncFn(u64) + Sync) {
    let next = AtomicU64::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let mut runtime = tokio::runtime::Builder::new_current_thread();
                let runtime = runtime.enable_all().build().unwrap();
                loop {
                    let n = next.fetch_add(1, Relaxed);
                    if n >= count {
                        return;
                    }
                    runtime.block_on(round(n));
                }
            });
        }
    });
}

#[test]
fn any_part_of_the_unsynced_survives() {
    rounds(20, async |round| {
        every_call(|_| None, |at| Some(round * 1000 + at)).await;
    });
}

#[test]
fn the_recovery_crashes_too() {
    rounds(60, async |round| {
        every_call(|_| Some(round), |_| None).await;
        every_call(|_| Some(round), |at| Some(round * 1000 + at)).await;
    });
}

/// The process stops at some call, or a sync fails and it is restarted. The kernel
/// still shows everything. Then the power goes off during the recovery, so whatever
/// the recovery relied on must have been made durable first.
async fn restart_then_crash(first: (u64, Option<Op>, Fault), again: u64, seed: u64) -> bool {
    let mut config = small();
    // The keeper can turn the power off while the check reads. Without patience, what
    // cannot be read then counts as lost.
    config.read_patience = Duration::from_secs(3600);
    let fs = SimFs::new();
    fs.set_rng(Rng::new(seed));
    let (skip, op, fault) = first;
    fs.fail(skip, op, fault);
    let mut model = Model::default();
    let mut failed = true;
    if let Ok(log) = open(&fs, &config) {
        model.id = Some(log.log_id().to_owned());
        failed = workload(&log, &mut model).await.is_err();
        failed |= log.metrics().refuses_writes.is_some();
    }
    fs.restart();
    fs.fail(again, None, Fault::PowerOff);
    if let Ok(log) = open(&fs, &config) {
        // What it shows must stay, also if the power goes off now.
        let _ = model.check(&log).await;
    }
    fs.crash(Some(Rng::new(seed ^ 0x55aa)));
    let log = open(&fs, &config).unwrap();
    model.check(&log).await.unwrap();
    model
        .append(&log, Events, &[vec![9], vec![2000]])
        .await
        .unwrap();
    model.check(&log).await.unwrap();
    failed
}

#[test]
fn a_restart_and_then_a_power_loss() {
    rounds(60, async |again| {
        for (op, fault) in [
            (None, Fault::Kill),
            (Some(Op::Sync), Fault::Eio),
            (Some(Op::SyncDir), Fault::Eio),
        ] {
            let mut skip = 0;
            loop {
                let seed = skip * 100 + again;
                let round = restart_then_crash((skip, op, fault), again, seed);
                // Its place in the output is otherwise lost among eight threads.
                match AssertUnwindSafe(round).catch_unwind().await {
                    Ok(true) => skip += 1,
                    Ok(false) => break,
                    Err(why) => {
                        eprintln!("failed at {op:?} {fault:?}, skip {skip}, again {again}");
                        std::panic::resume_unwind(why);
                    }
                }
            }
            assert!(skip > 10, "{op:?} {fault:?}: {skip}");
        }
    });
}

/// These tests would notice a log that forgets to sync.
#[tokio::test]
async fn missing_syncs_are_noticed() {
    for (files, dirs) in [(true, false), (false, true)] {
        let run = async {
            let mut at = 0;
            loop {
                let fs = SimFs::new();
                fs.lie(files, dirs);
                if !crash_at(&fs, at, None, None).await {
                    return;
                }
                at += 1;
            }
        };
        let result = AssertUnwindSafe(run).catch_unwind().await;
        assert!(result.is_err(), "files: {files}, directories: {dirs}");
    }
}
