//! What a log must contain, and random operations that check it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use app_core::log::{Consumer, DurableLog, Entry, LogError, Offset, Position, Start, Stream};
use bytes::Bytes;
use proptest::prelude::*;

use super::super::{Config, DiskLog, Limits};
use super::sim::{Fault, Op, ROOT, Rng, SimFs};

pub const STREAMS: [Stream; 2] = [Stream::Events, Stream::Replay];
pub const CONSUMERS: [Consumer; 2] = [Consumer::Ingest, Consumer::Mirror];

/// Small segments, deleted as early as possible.
pub fn small() -> Config {
    let limits = Limits {
        max_bytes: 1 << 30,
        min_free_bytes: 0,
        retention: Duration::ZERO,
    };
    Config {
        streams: STREAMS.map(|stream| (stream, limits)).to_vec(),
        segment_bytes: 3000,
        read_patience: Duration::ZERO,
        ..Config::new(Path::new(ROOT), 0)
    }
}

pub fn open(fs: &SimFs, config: &Config) -> Result<DiskLog, LogError> {
    DiskLog::open_on(fs, config)
}

#[derive(Default)]
struct StreamModel {
    /// Every record that was acknowledged or seen, also deleted ones.
    known: BTreeMap<Offset, Bytes>,
    /// Sent, but failed or was interrupted.
    maybe: HashSet<Bytes>,
    positions: HashMap<Consumer, Position>,
    /// States that a failed change can have left.
    unsure: Option<(Consumer, Option<Position>)>,
}

#[derive(Default)]
pub struct Model {
    streams: HashMap<Stream, StreamModel>,
    sent: u64,
    pub id: Option<String>,
}

impl Model {
    pub fn payload(&mut self, size: usize) -> Bytes {
        self.sent += 1;
        let mut payload = self.sent.to_le_bytes().to_vec();
        payload.resize(8 + size, self.sent.to_le_bytes()[0]);
        payload.into()
    }

    fn of(&mut self, stream: Stream) -> &mut StreamModel {
        self.streams.entry(stream).or_default()
    }

    /// Runs appends at the same time, each with records of the given sizes.
    pub async fn append(
        &mut self,
        log: &DiskLog,
        stream: Stream,
        calls: &[Vec<usize>],
    ) -> Result<(), LogError> {
        let mut records: Vec<Vec<Bytes>> = Vec::new();
        for sizes in calls {
            records.push(sizes.iter().map(|&size| self.payload(size)).collect());
        }
        let running = records.iter().map(|r| log.append(stream, r.clone()));
        let results = futures::future::join_all(running).await;
        let model = self.of(stream);
        let mut failed = Ok(());
        for (records, result) in records.into_iter().zip(results) {
            match result {
                Ok(first) => {
                    for (offset, record) in (first..).zip(records) {
                        let before = model.known.insert(offset, record);
                        assert!(before.is_none(), "offset {offset} was used twice");
                    }
                }
                Err(error) => {
                    model.maybe.extend(records);
                    failed = Err(error);
                }
            }
        }
        failed
    }

    /// Runs a change of a position. `to` is what it does if it works.
    async fn change<T>(
        &mut self,
        stream: Stream,
        consumer: Consumer,
        to: Option<Position>,
        call: impl Future<Output = Result<T, LogError>>,
    ) -> Result<(), LogError> {
        let model = self.of(stream);
        match call.await {
            Ok(_) => {
                match to {
                    Some(to) => model.positions.insert(consumer, to),
                    None => model.positions.remove(&consumer),
                };
                Ok(())
            }
            Err(error) => {
                assert!(matches!(error, LogError::Io(_)), "{error}");
                model.unsure = Some((consumer, to));
                Err(error)
            }
        }
    }

    pub async fn register(
        &mut self,
        log: &DiskLog,
        stream: Stream,
        consumer: Consumer,
        start: Start,
    ) -> Result<(), LogError> {
        let bounds = settled_bounds(log, stream).await?;
        let known = self.of(stream).positions.get(&consumer).copied();
        let to = known.unwrap_or(at(start, &bounds));
        let call = log.register(stream, consumer, start);
        self.change(stream, consumer, Some(to), call).await
    }

    pub async fn unregister(
        &mut self,
        log: &DiskLog,
        stream: Stream,
        consumer: Consumer,
    ) -> Result<(), LogError> {
        let call = log.unregister(stream, consumer);
        self.change(stream, consumer, None, call).await
    }

    /// Does nothing if the consumer is not registered.
    pub async fn reset(
        &mut self,
        log: &DiskLog,
        stream: Stream,
        consumer: Consumer,
        start: Start,
    ) -> Result<(), LogError> {
        if !self.of(stream).positions.contains_key(&consumer) {
            return Ok(());
        }
        let to = at(start, &settled_bounds(log, stream).await?);
        let call = log.reset(stream, consumer, start);
        self.change(stream, consumer, Some(to), call).await
    }

    /// Prepares or commits up to `part` of what is left, in percent.
    pub async fn advance(
        &mut self,
        log: &DiskLog,
        stream: Stream,
        consumer: Consumer,
        part: u64,
        commit: bool,
    ) -> Result<(), LogError> {
        let end = log.bounds(stream).await?.end;
        let Some(&position) = self.of(stream).positions.get(&consumer) else {
            return Ok(());
        };
        let left = end - position.committed;
        let next = position.committed + (left * part).div_ceil(100);
        let next = position.prepared.unwrap_or(next);
        if commit {
            let to = Position {
                committed: next,
                prepared: None,
            };
            let call = log.commit(stream, consumer, next);
            return self.change(stream, consumer, Some(to), call).await;
        }
        if next == position.committed {
            return Ok(());
        }
        let to = Position {
            prepared: Some(next),
            ..position
        };
        let call = log.prepare(stream, consumer, next);
        self.change(stream, consumer, Some(to), call).await
    }

    /// Checks positions and every kept record. Records nobody was told about
    /// may be there, but once seen they must stay.
    pub async fn check(&mut self, log: &DiskLog) -> Result<(), LogError> {
        let id = self.id.get_or_insert(log.log_id().to_owned());
        assert_eq!(id, log.log_id());
        for stream in STREAMS {
            let model = self.of(stream);
            for consumer in CONSUMERS {
                let found = match log.position(stream, consumer).await {
                    Err(LogError::NotRegistered) => None,
                    found => Some(found?),
                };
                let expected = model.positions.get(&consumer).copied();
                let maybe = model.unsure.filter(|unsure| unsure.0 == consumer);
                let maybe = maybe.map(|unsure| unsure.1);
                assert!(
                    found == expected || Some(found) == maybe,
                    "{stream:?} {consumer:?}: {found:?}, not {expected:?} or {maybe:?}"
                );
                match found {
                    Some(found) => model.positions.insert(consumer, found),
                    None => model.positions.remove(&consumer),
                };
            }
            model.unsure = None;

            let bounds = log.bounds(stream).await?;
            let passed = model.positions.values().map(|p| p.committed).min();
            if bounds.start > 0 {
                // An unregistered consumer can have allowed more.
                let limit = passed.unwrap_or(bounds.end);
                assert!(bounds.start <= limit, "{bounds:?} deleted before {limit}");
            }
            let mut next = bounds.start;
            while next < bounds.end {
                let batch = log.read(stream, next, None, 2000).await?;
                assert!(batch.next > next);
                for entry in batch.entries {
                    let Entry::Record(record) = entry else {
                        panic!("{stream:?} {bounds:?}: {entry:?}");
                    };
                    assert_eq!(record.offset, next);
                    next += 1;
                    match model.known.get(&record.offset) {
                        Some(known) => assert_eq!(known, &record.payload, "at {next} - 1"),
                        None => {
                            let sent = model.maybe.remove(&record.payload);
                            assert!(sent, "{stream:?} has an unknown record or one twice");
                            model.known.insert(record.offset, record.payload);
                        }
                    }
                }
                assert_eq!(next, batch.next);
            }
            let end = model.known.last_key_value().map_or(0, |r| r.0 + 1);
            assert_eq!(bounds.end, end, "{stream:?} lost its last records");
        }
        Ok(())
    }
}

/// Segments are deleted after the answer to a commit, but before the next call.
async fn settled_bounds(
    log: &DiskLog,
    stream: Stream,
) -> Result<std::ops::Range<Offset>, LogError> {
    // The first one can undo a failed change, which can allow a deletion too.
    let _ = log.position(stream, Consumer::Ingest).await;
    match log.position(stream, Consumer::Ingest).await {
        Ok(_) | Err(LogError::NotRegistered) => log.bounds(stream).await,
        Err(error) => Err(error),
    }
}

fn at(start: Start, bounds: &std::ops::Range<Offset>) -> Position {
    let committed = match start {
        Start::Oldest => bounds.start,
        Start::End => bounds.end,
        Start::At(offset) => offset,
    };
    Position {
        committed,
        prepared: None,
    }
}

#[derive(Debug, Clone)]
enum Step {
    Append(usize, Vec<Vec<usize>>),
    Register(usize, usize, bool),
    Unregister(usize, usize),
    /// Percent of the kept records.
    Reset(usize, usize, u64),
    Advance(usize, usize, u64, bool),
    Reopen,
    /// Seed for what survives, or nothing does.
    Crash(Option<u64>),
    /// The next restart loses power after this many calls, and starts again.
    CrashRecovery(u64),
    /// At the next restart, this call of the first attempt fails. The kernel goes on
    /// showing what it could not store.
    FailedOpen(u64, Option<Op>),
    /// One block of a segment cannot be read for a while.
    Unreadable(usize, usize, u64),
    /// After this many calls.
    Fault(u64, Option<Op>, Fault),
    Check,
}

/// On one line, since only the end of a long output may be kept.
#[derive(Clone)]
struct Case(Vec<Step>);

impl std::fmt::Debug for Case {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

/// The first failing case, whole, in `target/disk-log-failures`. What proptest prints is
/// a smaller one, and that can be wrong if the failure depends on the threads.
fn keep(steps: &[Step], seed: u64, panic: &(dyn std::any::Any + Send)) {
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| {
        let text = panic.downcast_ref::<String>().map(String::as_str);
        let text = text
            .or(panic.downcast_ref::<&str>().copied())
            .unwrap_or("?");
        let program = std::env::current_exe().unwrap();
        let mut above = program.ancestors();
        let target = above.find(|path| path.ends_with("target"));
        let directory = target.map_or(std::env::temp_dir(), Path::to_path_buf);
        let path = directory.join(format!("disk-log-failures/{seed}.txt"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("{text}\nseed {seed}\n{steps:?}\n")).unwrap();
        eprintln!("the first failing case is in {}", path.display());
    });
}

fn steps() -> impl Strategy<Value = Case> {
    let stream = 0..2_usize;
    let consumer = 0..2_usize;
    let size = prop_oneof![4 => 0..100_usize, 2 => 100..1500_usize, 1 => 1500..9000_usize];
    let calls = prop::collection::vec(prop::collection::vec(size, 1..4), 1..5);
    let on = (stream.clone(), consumer.clone());
    let op = prop_oneof![
        Just(None),
        Just(Some(Op::Sync)),
        Just(Some(Op::SyncDir)),
        Just(Some(Op::Write)),
        Just(Some(Op::Create)),
        Just(Some(Op::Remove)),
    ];
    let fault = prop_oneof![
        3 => Just(Fault::PowerOff),
        1 => Just(Fault::Eio),
        1 => Just(Fault::ShortThenFull),
        1 => Just(Fault::Partial),
    ];
    let step = prop_oneof![
        8 => (stream.clone(), calls).prop_map(|(s, c)| Step::Append(s, c)),
        3 => (on.clone(), any::<bool>()).prop_map(|((s, c), end)| Step::Register(s, c, end)),
        1 => on.clone().prop_map(|(s, c)| Step::Unregister(s, c)),
        1 => (on.clone(), 0..=100_u64).prop_map(|((s, c), p)| Step::Reset(s, c, p)),
        6 => (on, 0..=100_u64, any::<bool>())
            .prop_map(|((s, c), p, commit)| Step::Advance(s, c, p, commit)),
        2 => Just(Step::Reopen),
        2 => any::<Option<u64>>().prop_map(Step::Crash),
        3 => (0..12_u64, op, fault).prop_map(|(n, op, f)| Step::Fault(n, op, f)),
        // The disk cannot store names, which the writer and the keeper both add.
        2 => (0..3_u64).prop_map(|n| Step::Fault(n, Some(Op::SyncDir), Fault::Eio)),
        2 => (0..60_u64).prop_map(Step::CrashRecovery),
        2 => failed_open().prop_map(|(n, op)| Step::FailedOpen(n, op)),
        1 => (0..2_usize, any::<usize>(), 0..3_u64)
            .prop_map(|(s, segment, block)| Step::Unreadable(s, segment, block)),
        2 => Just(Step::Check),
    ];
    let first = failed_open().prop_map(|(n, op)| Step::FailedOpen(n, op));
    let first = prop::option::weighted(0.3, first);
    let steps = prop::collection::vec(step, 1..40);
    (first, steps).prop_map(|(first, steps)| Case(first.into_iter().chain(steps).collect()))
}

fn failed_open() -> impl Strategy<Value = (u64, Option<Op>)> {
    prop_oneof![
        3 => (0..12_u64).prop_map(|n| (n, Some(Op::SyncDir))),
        1 => (0..12_u64).prop_map(|n| (n, Some(Op::Sync))),
        1 => (0..60_u64).prop_map(|n| (n, None)),
    ]
}

/// The process stops with an error, and is started again.
fn fail_to_open(fs: &SimFs, config: &Config, (skip, op): (u64, Option<Op>)) {
    fs.fail(skip, op, Fault::Eio);
    drop(open(fs, config));
    fs.clear_faults();
}

async fn run(steps: Vec<Step>, seed: u64) {
    let fs = SimFs::new();
    fs.set_rng(Rng::new(seed));
    fs.set_delays(Rng::new(!seed));
    let mut config = small();
    config.read_patience = Duration::from_secs(3600);
    let mut model = Model::default();
    let mut steps = steps;
    // The very first one can fail too.
    if let Some(&Step::FailedOpen(skip, op)) = steps.first() {
        fail_to_open(&fs, &config, (skip, op));
        steps.remove(0);
    }
    let mut open_log = Some(open(&fs, &config).unwrap());
    config.create = false;
    let mut faults = false;
    let mut crash_recovery = None;
    let mut failed_open = None;
    for step in steps {
        // Whatever failed, a process can always be started again.
        let Some(log) = &open_log else {
            unreachable!("reopened after each step")
        };
        let result = match step.clone() {
            Step::Append(s, calls) => {
                let result = model.append(log, STREAMS[s], &calls).await;
                if let Err(LogError::Unavailable(_)) = result {
                    let again = model.append(log, STREAMS[1 - s], &[vec![1]]).await;
                    assert!(
                        matches!(again, Err(LogError::Unavailable(_))),
                        "accepts records after a failed sync"
                    );
                }
                result
            }
            Step::Register(s, c, end) => {
                let start = if end { Start::End } else { Start::Oldest };
                model.register(log, STREAMS[s], CONSUMERS[c], start).await
            }
            Step::Unregister(s, c) => model.unregister(log, STREAMS[s], CONSUMERS[c]).await,
            Step::Reset(s, c, part) => match settled_bounds(log, STREAMS[s]).await {
                Ok(bounds) => {
                    let offset = bounds.start + (bounds.end - bounds.start) * part / 100;
                    let start = Start::At(offset);
                    model.reset(log, STREAMS[s], CONSUMERS[c], start).await
                }
                Err(error) => Err(error),
            },
            Step::Advance(s, c, part, commit) => {
                let (stream, consumer) = (STREAMS[s], CONSUMERS[c]);
                model.advance(log, stream, consumer, part, commit).await
            }
            Step::Fault(skip, op, fault) => {
                fs.fail(skip, op, fault);
                faults = true;
                Ok(())
            }
            Step::Check => model.check(log).await,
            Step::CrashRecovery(calls) => {
                crash_recovery = Some(calls);
                Ok(())
            }
            Step::FailedOpen(calls, op) => {
                failed_open = Some((calls, op));
                Ok(())
            }
            Step::Unreadable(s, segment, block) => {
                // The power can go off at any time, while a segment is deleted.
                let names = fs.try_names(STREAMS[s].name()).unwrap_or_default();
                let names = names.into_iter().filter(|n| n.ends_with(".seg"));
                let names: Vec<_> = names.collect();
                if let Some(name) = names.get(segment % names.len().max(1)) {
                    let path = format!("{}/{name}", STREAMS[s].name());
                    fs.break_block(&path, block * 4096);
                    // Finds everything or fails, but reports no loss.
                    let _ = model.check(log).await;
                    fs.heal();
                }
                Ok(())
            }
            Step::Reopen | Step::Crash(_) => Ok(()),
        };
        if let Err(error) = &result {
            assert!(faults, "{step:?} failed without a fault: {error}");
        }
        let mut crash = match step {
            Step::Crash(seed) => Some(seed),
            _ if fs.is_off() => Some(Some(seed)),
            _ => None,
        };
        if crash.is_none() && result.is_err() {
            // The log still works, apart from appends, and knows its positions.
            fs.clear_faults();
            faults = false;
            // It can have gone off just before that.
            if fs.is_off() {
                crash = Some(Some(seed));
            } else {
                model.check(log).await.unwrap();
            }
        }
        let restart = matches!(result, Err(LogError::Unavailable(_)))
            || log.metrics().refuses_writes.is_some()
            || matches!(step, Step::Reopen);
        if crash.is_some() || restart {
            drop(open_log.take());
            // Closing writes too, so the power can go off there.
            match crash.or(fs.is_off().then_some(Some(seed))) {
                Some(seed) => fs.crash(seed.map(Rng::new)),
                None => fs.clear_faults(),
            }
            faults = false;
            if let Some(fault) = failed_open.take() {
                fail_to_open(&fs, &config, fault);
            }
            if let Some(calls) = crash_recovery.take() {
                fs.fail(calls, None, Fault::PowerOff);
                drop(open(&fs, &config));
                fs.crash(Some(Rng::new(seed ^ calls)));
            }
            let log = open(&fs, &config).unwrap();
            model.check(&log).await.unwrap();
            open_log = Some(log);
        }
    }
    fs.clear_faults();
    if fs.is_off() {
        drop(open_log);
        fs.crash(None);
        open_log = Some(open(&fs, &config).unwrap());
    }
    let log = open_log.unwrap();
    model.check(&log).await.unwrap();
}

fn cases() -> u32 {
    let cases = std::env::var("DISK_LOG_CASES").ok();
    cases.map_or(400, |cases| cases.parse().unwrap())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(), failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn random_operations_match_the_model(Case(steps) in steps(), seed in any::<u64>()) {
        let test = || repeat(&steps, std::iter::once(seed));
        if let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(test)) {
            keep(&steps, seed, &*panic);
            std::panic::resume_unwind(panic);
        }
    }
}

/// Each as often as it takes to see the threads in every order.
fn repeat(steps: &[Step], seeds: impl Iterator<Item = u64>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for seed in seeds {
        runtime.block_on(run(steps.to_vec(), seed));
    }
}

/// The keeper deletes a segment while the writer makes a new one. The disk reports only
/// to the keeper that it could not store the names, but the writer must not acknowledge
/// anything either.
#[test]
fn a_failed_deletion_stops_the_writer() {
    let records = || Step::Append(0, vec![vec![3000]]);
    let steps = [
        records(),
        records(),
        Step::Register(0, 0, false),
        Step::Fault(0, Some(Op::SyncDir), Fault::Eio),
        Step::Advance(0, 0, 50, true),
        records(),
        Step::Crash(None),
    ];
    repeat(&steps, 0..3000);
}

/// Opening fails at any sync, and works at the next attempt although the kernel only
/// shows what it could not store. What is acknowledged then must survive a power loss.
#[test]
fn a_failed_opening_leaves_nothing_that_only_looks_durable() {
    for op in [Op::Sync, Op::SyncDir] {
        for skip in 0..25 {
            let steps = [
                Step::FailedOpen(skip, Some(op)),
                Step::Append(0, vec![vec![3000], vec![5]]),
                Step::Append(1, vec![vec![5]]),
                Step::Register(0, 0, false),
                Step::FailedOpen(skip, Some(op)),
                Step::Reopen,
                Step::Append(0, vec![vec![5]]),
                Step::Append(1, vec![vec![5]]),
                Step::Crash(None),
            ];
            repeat(&steps, 0..4);
        }
    }
}

/// The next opening finds what a failed one left, and the power goes off during it.
#[test]
fn the_power_goes_off_after_a_failed_opening() {
    for (op, calls) in [(None, 30), (Some(Op::Sync), 8), (Some(Op::SyncDir), 8)] {
        for failed in 0..calls {
            for crashed in 0..60 {
                let steps = [
                    Step::Append(0, vec![vec![5]]),
                    Step::FailedOpen(failed, op),
                    Step::CrashRecovery(crashed),
                    Step::Append(1, vec![vec![5]]),
                    Step::Reopen,
                ];
                repeat(&steps, failed..=failed);
            }
        }
    }
}

/// The answer to `Register` comes before a segment is deleted, and the power goes off
/// during that: between two steps, or in the next one.
#[test]
fn the_power_goes_off_between_two_steps() {
    let steps = [
        Step::Append(0, vec![vec![7884], vec![64, 31, 1285], vec![76, 14]]),
        Step::Reopen,
        Step::Fault(5, None, Fault::PowerOff),
        Step::Register(0, 0, true),
        Step::Unreadable(1, 0, 2),
        Step::Advance(0, 1, 43, false),
        Step::Append(1, vec![vec![974, 0, 5], vec![74, 7663]]),
    ];
    repeat(&steps, 0..1000);
}
