//! From the log to ClickHouse, one batch at a time.
//!
//! The order of the steps makes a crash at any point harmless. `prepare` fixes which
//! records belong to the batch, and the [`Plan`](crate::plan::Plan) what is decided
//! about them. All later steps can be repeated: persons and ClickHouse know the batch by
//! its token, and the rest sets values that do not depend on what was there. `commit`
//! comes last.
//!
//! A project whose own steps keep failing must not stop the others. Its events are
//! [set aside](crate::parked), and each file of them is a batch of its own later.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use app_core::context::Context;
use app_core::event::{CapturedEvent, LogRecord, RecordError};
use app_core::event_filter::{self, EventFilter};
use app_core::ids::{ProjectId, TeamId};
use app_core::log::{Consumer as Name, DurableLog, Entry, LogError, Offset, Record, Start, Stream};
use app_core::teams::Team;
use chrono::{DateTime, Utc};
use serde_json::json;
use tokio::time::Instant;

use crate::batch::{Batch, Event, Found};
use crate::definitions::Definitions;
use crate::files;
use crate::metrics::COUNTERS;
use crate::parked::{self, Kind, Parked};
use crate::plan::{PlanFile, PlannedTeam};
use crate::retry::{Backoff, Cause, until_done};
use crate::rules::Rules;
use crate::warnings::Warnings;
use crate::window::Window;

/// How the consumer trades speed for few and large inserts.
#[derive(Debug, Clone)]
pub struct Options {
    /// Time from one insert to the next, if there is not more to do. Each insert makes
    /// a part that ClickHouse has to merge.
    pub interval: Duration,
    /// Time for the events of one page view to come together.
    pub gather: Duration,
    /// Limits of a batch. It is in memory several times, in different forms.
    pub batch_bytes: usize,
    pub batch_events: usize,
    /// Limit of one insert. Large persons can make rows far larger than events.
    pub insert_bytes: usize,
    /// How much the large persons of a batch take in its rows. Each event has a copy of its
    /// person, so a small upload could write gigabytes, and everybody else would wait for that.
    pub person_bytes: usize,
    /// Longest wait between two attempts.
    pub retry: Duration,
    /// Time for one insert. Grows with each attempt.
    pub insert_timeout: Duration,
    /// How long a step for one project may fail, while Postgres answers, before its
    /// events are set aside so that the others go on.
    pub patience: Duration,
    /// How long an exception waits for its source maps, before it is stored without those
    /// that are not loaded.
    pub maps_patience: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(5),
            gather: Duration::from_millis(100),
            batch_bytes: 8 << 20,
            batch_events: 10_000,
            insert_bytes: 32 << 20,
            person_bytes: 32 << 20,
            retry: Duration::from_secs(30),
            insert_timeout: Duration::from_secs(60),
            patience: Duration::from_secs(30),
            maps_patience: Duration::from_secs(5 * 60),
        }
    }
}

/// The team directory can miss a new team for up to a second.
const ASK_AGAIN: Duration = Duration::from_millis(1500);
/// If an event is older than this, its team was there long before the directory was
/// asked. More than `ASK_AGAIN`, because clocks can be set back.
const LONG_AGO: chrono::Duration = chrono::Duration::seconds(10);
/// How long a token stays confirmed as unknown, and how many are kept. Without this,
/// clients with a wrong token would make every batch wait.
const REMEMBER_UNKNOWN: Duration = Duration::from_secs(60);
const MOST_UNKNOWN: usize = 10_000;

/// Most time between two attempts to work off the events of a project, as a multiple
/// of `retry`.
const MOST_POSTPONED: u32 = 16;
/// How often to look whether the source maps of a project are loaded.
const LOOK_AGAIN: Duration = Duration::from_millis(500);
/// And when loading ended without them, to try again.
const TRY_AGAIN: Duration = Duration::from_secs(5);
/// Differences between two looks at the clock that mean nothing.
const CLOCK: chrono::Duration = chrono::Duration::minutes(1);
/// How long events that were set aside are worked off while a batch of the log is due.
const THEIR_TURN: Duration = Duration::from_millis(500);
/// Files with waiting exceptions of one project. Each is stored on its own.
const MOST_WAITING_FILES: usize = 100;

pub struct Consumer {
    pub context: Context,
    pub options: Options,
    pub window: Window,
    pub definitions: Definitions,
    /// Teams that are marked as having events.
    pub marked: HashSet<TeamId>,
    pub errors: app_errors::Processor,
    pub plan_file: PlanFile,
    /// The process ended again and again with this batch, maybe for lack of memory.
    pub is_careful: bool,
    /// Known group types. The index of a type never changes.
    pub group_types: HashMap<ProjectId, HashMap<String, u8>>,
    /// Start of the last batch.
    last: Option<Instant>,
    /// The first record of the next batch, and when it was seen.
    seen: Option<(Offset, Instant)>,
    /// Since when events that were set aside are worked off, after the last batch.
    others: Option<Instant>,
    /// Tokens that no team has, and when that was confirmed.
    unknown: HashMap<String, Instant>,
    pub parked: Parked,
    /// Exceptions whose source maps are loaded.
    pub waiting: Parked,
    /// Events that were being worked off when the process ended.
    unfinished: Option<(Kind, parked::File)>,
    /// When to try the parked events of a token again, and the wait after that. All
    /// others are due.
    postponed: HashMap<String, (Instant, Duration)>,
    /// When to look again at the exceptions that wait, of all tokens at once.
    look: Instant,
    /// By token, when its exceptions were last worked off, or are to be tried again. The
    /// oldest is next.
    turns: HashMap<String, Instant>,
}

/// Less than nothing: the clock was set back.
fn is_over(waited: chrono::Duration, patience: Duration) -> bool {
    waited < -CLOCK || waited.to_std().unwrap_or_default() >= patience
}

/// A batch of the log that was just prepared.
type Next = (Range<Offset>, String, Vec<Entry>);

impl Consumer {
    /// Waits until the log and ClickHouse answer.
    pub async fn open(context: Context, options: Options) -> Self {
        let retry = options.retry;
        let register = async |stream| {
            until_done("register", retry, async |_| {
                let log = &context.log;
                log.register(stream, Name::Ingest, Start::Oldest).await
            })
            .await
        };
        let position = register(Stream::Events).await;
        // The replay consumer comes later. Until then its records must stay.
        register(Stream::Replay).await;
        let mut window = Window::new(context.config.cache_bytes / 4);
        until_done("window", retry, async |_| {
            window.load(&context.clickhouse).await
        })
        .await;
        let directory = context.config.data_dir.join("ingest");
        until_done("parked", retry, async |_| {
            files::prepare(&directory)?;
            files::prepare(&directory.join(Kind::Parked.name()))?;
            files::prepare(&directory.join(Kind::Waiting.name()))
        })
        .await;
        let plan_file = PlanFile::new(&directory);
        let mut both = vec![];
        for kind in [Kind::Parked, Kind::Waiting] {
            let open = async |_| Parked::open(directory.join(kind.name()), kind);
            let mut files = until_done("parked", retry, open).await;
            // The log still has these: the process ended before the commit, or the position
            // was moved back after a restore. They come again from there, in order.
            for file in files.since(position.committed) {
                let look = async |_| is_in_log(&*context.log, &file).await;
                if until_done("parked", retry, look).await {
                    until_done("parked", retry, async |_| files.remove(&file)).await;
                }
            }
            both.push(files);
        }
        let plan = until_done("plan", retry, async |_| plan_file.last().await).await;
        let unfinished = plan.and_then(|(batch, _)| {
            both.iter()
                .find_map(|files| Some((files.kind, files.named(&batch)?.clone())))
        });
        let (Some(waiting), Some(parked)) = (both.pop(), both.pop()) else {
            unreachable!("both were opened");
        };
        COUNTERS.is_open.store(true, Relaxed);
        tracing::info!(events = window.len(), "ingestion starts");
        Self {
            plan_file,
            is_careful: false,
            errors: app_errors::Processor::new(context.clone()),
            context,
            options,
            window,
            definitions: Definitions::default(),
            marked: HashSet::new(),
            group_types: HashMap::new(),
            last: None,
            seen: None,
            others: None,
            unknown: HashMap::new(),
            parked,
            waiting,
            unfinished,
            postponed: HashMap::new(),
            look: Instant::now(),
            turns: HashMap::new(),
        }
    }

    /// Goes on for ever. Can be dropped at any time, as after a crash.
    pub async fn run(&mut self) {
        loop {
            self.step().await;
        }
    }

    /// Waits for the next batch and finishes it.
    pub async fn step(&mut self) {
        let log = self.context.log.clone();
        let retry = self.options.retry;
        let position = until_done("position", retry, async |_| {
            log.position(Stream::Events, Name::Ingest).await
        })
        .await;
        let start = position.committed;
        let (range, token, entries) = match position.prepared {
            Some(end) => {
                let prepare = async |_| self.prepare(end).await;
                let token = until_done("prepare", retry, prepare).await;
                let entries = self.read(start..end).await;
                if let Some((_, offset, version)) = newer(&entries) {
                    self.stop(offset, version);
                    return tokio::time::sleep(retry).await;
                }
                (start..end, token, entries)
            }
            None => {
                // One batch is finished before the next begins, since there is one plan.
                if let Some((kind, file)) = self.unfinished.take() {
                    return self.work_off(kind, file, true).await;
                }
                // They and the log take turns, however much there is of either.
                let is_over = self
                    .others
                    .is_some_and(|since| since.elapsed() >= THEIR_TURN)
                    && matches!(self.due(start).await, Ok(Some(due)) if due <= Instant::now());
                let next_due = self.next_due();
                if !is_over {
                    if let Some(file) = self.next_waiting().await {
                        self.others.get_or_insert_with(Instant::now);
                        return self.work_off(Kind::Waiting, file, false).await;
                    }
                    if let Some((token, due)) = &next_due
                        && *due <= Instant::now()
                        && let Some(file) = self.parked.first(token).cloned()
                    {
                        self.others.get_or_insert_with(Instant::now);
                        return self.work_off(Kind::Parked, file, false).await;
                    }
                }
                let has_parked = next_due.is_some();
                let look = (!self.waiting.is_empty()).then_some(self.look);
                let has_due = has_parked || look.is_some();
                let due = next_due.map_or_else(Instant::now, |(_, due)| due);
                // These files are not part of the log's limit, so they need one too.
                // The log is the better place to wait.
                if has_parked && self.parked.bytes() >= self.context.config.log_max_bytes / 10 {
                    let reason = "too many events of failing projects are set aside";
                    COUNTERS.stopped("ingest", reason.into());
                    self.others = None;
                    return tokio::time::sleep_until(due).await;
                }
                let due = match look {
                    Some(look) if !has_parked || look < due => look,
                    _ => due,
                };
                let ready = tokio::select! {
                    biased;
                    ready = self.ready(start) => ready,
                    () = tokio::time::sleep_until(due), if has_due => return,
                };
                self.others = None;
                let next = match ready {
                    Ok(()) => self.next(start).await,
                    Err(error) => Err(error),
                };
                match next {
                    Ok(Some(next)) => next,
                    Ok(None) => return,
                    Err(error) => {
                        COUNTERS.error("read");
                        tracing::warn!(cause = error.reason(), "cannot prepare a batch");
                        tokio::time::sleep(retry / 30).await;
                        return;
                    }
                }
            }
        };
        COUNTERS.goes_on("ingest");
        let started = Instant::now();
        let is_repeat = position.prepared.is_some();
        if is_repeat {
            tracing::info!(?range, "finishing a batch from before the restart");
        }
        let batch = Batch {
            log_token: token.clone(),
            token,
            entries,
            is_repeat,
            found: None,
            waited: None,
        };
        let stored = self.process(batch).await.unwrap_or(0);
        until_done("commit", retry, async |_| {
            log.commit(Stream::Events, Name::Ingest, range.end).await
        })
        .await;
        COUNTERS.last_batch_events.store(stored, Relaxed);
        COUNTERS
            .last_batch_ms
            .store(started.elapsed().as_millis() as u64, Relaxed);
        COUNTERS.batches.fetch_add(1, Relaxed);
    }

    /// The version before this one wrote nothing that it could not read itself. So this
    /// is the older one, after a rollback, and the record is good.
    fn stop(&self, offset: Offset, version: u8) {
        let reason = format!(
            "the log has a record of a newer version of this server: offset {offset}, \
             format {version}. Start the newer version again"
        );
        COUNTERS.stopped("ingest", reason);
    }

    /// The token whose parked events are tried next, and when.
    fn next_due(&self) -> Option<(String, Instant)> {
        let now = Instant::now();
        let tokens = self.parked.tokens().into_iter();
        let due = tokens.map(|token| {
            let due = self.postponed.get(&token).map_or(now, |(due, _)| *due);
            (token, due)
        });
        due.min_by_key(|(_, due)| *due)
    }

    /// The next exceptions whose source maps are loaded, or do not come in time.
    async fn next_waiting(&mut self) -> Option<parked::File> {
        let now = Instant::now();
        if self.look > now {
            return None;
        }
        let mut tokens = self.waiting.tokens();
        self.turns.retain(|token, _| tokens.contains(token));
        tokens.retain(|token| self.turns.get(token).is_none_or(|due| *due <= now));
        tokens.sort_by_key(|token| self.turns.get(token).copied());
        for token in tokens {
            let file = self.waiting.first(&token)?.clone();
            let team = self.context.teams.by_token_to_store(&token).await;
            let is_loading = matches!(team, Ok(Some(team)) if self.errors.is_loading(team.id));
            if !is_loading || self.is_over(&file) {
                return Some(file);
            }
        }
        self.look = now + LOOK_AGAIN;
        None
    }

    /// Whether these exceptions have waited long enough for their source maps.
    fn is_over(&self, file: &parked::File) -> bool {
        let patience = self.options.maps_patience;
        file.since
            .is_none_or(|since| is_over(Utc::now() - since, patience))
    }

    /// Whether more exceptions of this project may wait. Otherwise they are stored without
    /// their source maps: nobody else may have to wait for them.
    pub fn may_wait(&self, token: &str) -> bool {
        let most = self.context.config.log_max_bytes / 20;
        let (files, bytes) = self.waiting.size_of(token);
        files < MOST_WAITING_FILES && bytes < most / 4 && self.waiting.bytes() < most
    }

    pub fn files(&mut self, kind: Kind) -> &mut Parked {
        match kind {
            Kind::Parked => &mut self.parked,
            Kind::Waiting => &mut self.waiting,
        }
    }

    fn put_off(&mut self, kind: Kind, token: &str) {
        match kind {
            Kind::Parked => self.postpone(token),
            Kind::Waiting => {
                let due = Instant::now() + TRY_AGAIN.min(self.options.retry);
                self.turns.insert(token.to_owned(), due);
            }
        }
    }

    /// Tries the parked events of a token later, and then later still.
    pub fn postpone(&mut self, token: &str) {
        let retry = self.options.retry;
        let delay = self.postponed.get(token).map_or(retry, |(_, delay)| *delay);
        let next = (delay * 2).min(retry * MOST_POSTPONED);
        self.postponed
            .insert(token.to_owned(), (Instant::now() + delay, next));
    }

    pub fn is_postponed(&self, token: &str) -> bool {
        self.postponed.contains_key(token)
    }

    /// Stores events that were set aside, as a batch of their own. If their project still
    /// fails, or their source maps are not there, they stay.
    async fn work_off(&mut self, kind: Kind, file: parked::File, is_repeat: bool) {
        use std::io::ErrorKind::{InvalidData, NotFound, UnexpectedEof};
        let retry = self.options.retry;
        let token = file.token.clone();
        let records = match Parked::records(&file) {
            Ok(records) => records,
            Err(error) if matches!(error.kind(), InvalidData | NotFound | UnexpectedEof) => {
                let rescue = async |_| self.files(kind).rescue(&file);
                let lost = until_done("parked", retry, rescue).await;
                if lost == 0 {
                    return;
                }
                let mut warnings = Warnings::default();
                let sample = json!({ "first": file.first });
                warnings.add(None, "parked_file_damaged", Utc::now(), lost, sample);
                let postgres = &self.context.postgres;
                return until_done("warnings", retry, async |_| {
                    warnings.save(postgres, &file.batch).await
                })
                .await;
            }
            Err(error) => {
                COUNTERS.error("parked");
                tracing::warn!(cause = error.reason(), "parked events cannot be read now");
                return self.put_off(kind, &token);
            }
        };
        let entries: Vec<_> = records.into_iter().map(Entry::Record).collect();
        if let Some((_, _, version)) = newer(&entries) {
            tracing::error!(
                version,
                "parked events are of a newer version of this server"
            );
            return self.put_off(kind, &token);
        }
        // A plan has the project already.
        let mut found = Found::new();
        if !is_repeat {
            match self.context.teams.by_token_to_store(&token).await {
                Ok(team) => {
                    found.insert(token.clone(), team.as_deref().map(planned));
                }
                Err(error) => {
                    COUNTERS.error("teams");
                    let cause = error.reason();
                    tracing::warn!(cause, "the project of parked events cannot be looked up");
                    return self.put_off(kind, &token);
                }
            }
        }
        let batch = Batch {
            token: file.batch.clone(),
            log_token: file.log_batch.clone(),
            entries,
            is_repeat,
            found: Some(found),
            waited: (kind == Kind::Waiting).then(|| self.is_over(&file)),
        };
        if self.process(batch).await.is_none() {
            return self.put_off(kind, &token);
        }
        // As the commit: from here on it is done.
        until_done("parked", retry, async |_| self.files(kind).remove(&file)).await;
        until_done("plan", retry, async |_| self.plan_file.clear().await).await;
        match kind {
            Kind::Parked => drop(self.postponed.remove(&token)),
            Kind::Waiting => drop(self.turns.insert(token, Instant::now())),
        }
    }

    /// Fixes the batch. Returns its token, which is the same after a restart.
    async fn prepare(&self, end: Offset) -> Result<String, LogError> {
        let log = &self.context.log;
        log.prepare(Stream::Events, Name::Ingest, end).await
    }

    /// When a batch from here on is due. `None`: the log has nothing for it.
    async fn due(&mut self, start: Offset) -> Result<Option<Instant>, LogError> {
        let end = self.context.log.bounds(Stream::Events).await?.end;
        let now = Instant::now();
        let waiting = end.saturating_sub(start);
        if waiting == 0 {
            return Ok(None);
        }
        // A large backlog of large events is seen one batch later.
        if waiting >= self.options.batch_events as u64 {
            return Ok(Some(now));
        }
        let seen = self.seen.filter(|(offset, _)| *offset == start);
        let (_, seen) = *self.seen.insert(seen.unwrap_or((start, now)));
        let gathered = seen + self.options.gather;
        let last = self.last.map(|last| last + self.options.interval);
        Ok(Some(last.map_or(gathered, |last| last.max(gathered))))
    }

    /// Waits until a batch from here on is due. Dropping it and asking again takes no longer.
    async fn ready(&mut self, start: Offset) -> Result<(), LogError> {
        let log = self.context.log.clone();
        log.wait_for(Stream::Events, start).await?;
        if let Some(due) = self.due(start).await? {
            tokio::time::sleep_until(due).await;
        }
        Ok(())
    }

    /// Prepares a batch of what the log has. `None`: it cannot go on now.
    async fn next(&mut self, start: Offset) -> Result<Option<Next>, LogError> {
        let log = &self.context.log;
        let mut batch = log
            .read(Stream::Events, start, None, self.options.batch_bytes)
            .await?;
        let is_full = batch.next < log.bounds(Stream::Events).await?.end;
        self.last = (!is_full).then(Instant::now);
        let mut count = 0;
        let fits = batch.entries.iter().take_while(|entry| {
            count += u64::from(matches!(entry, Entry::Record(_)));
            count <= self.options.batch_events as u64
        });
        let fits = fits.count();
        if let Some(Entry::Record(first)) = batch.entries.get(fits) {
            batch.next = first.offset;
            batch.entries.truncate(fits);
            self.last = None;
        }
        if let Some((index, offset, version)) = newer(&batch.entries) {
            if index == 0 {
                self.stop(offset, version);
                tokio::time::sleep(self.options.retry).await;
                return Ok(None);
            }
            batch.next = offset;
            batch.entries.truncate(index);
        }
        self.plan_file.clear().await?;
        let token = self.prepare(batch.next).await?;
        Ok(Some((start..batch.next, token, batch.entries)))
    }

    async fn read(&self, range: Range<Offset>) -> Vec<Entry> {
        let mut entries = vec![];
        let mut from = range.start;
        while from < range.end {
            let batch = until_done("read", self.options.retry, async |_| {
                let limit = self.options.batch_bytes;
                self.context
                    .log
                    .read(Stream::Events, from, Some(range.end), limit)
                    .await
            })
            .await;
            from = batch.next;
            entries.extend(batch.entries);
        }
        entries
    }

    /// Asks for each token until there is an answer. Also returns the tokens whose
    /// events have to be parked.
    pub async fn find_teams(&mut self, events: &[Event]) -> (Found, HashSet<String>) {
        let mut newest: BTreeMap<&str, DateTime<Utc>> = BTreeMap::new();
        for Event { captured, .. } in events {
            let newest = newest.entry(&captured.token).or_default();
            *newest = captured.received_at.max(*newest);
        }
        let mut found = Found::new();
        let mut failing = HashSet::new();
        // Until all of its files are worked off, so that events stay in order.
        let (parked, ask): (Vec<&str>, Vec<&str>) = newest
            .keys()
            .copied()
            .partition(|token| self.parked.has(token));
        failing.extend(parked.into_iter().map(str::to_owned));

        self.unknown
            .retain(|_, confirmed| confirmed.elapsed() < REMEMBER_UNKNOWN);
        let long_ago = Utc::now() - LONG_AGO;
        self.ask(ask, &mut found, &mut failing).await;
        let unsure = found.iter().filter(|(token, team)| {
            team.is_none()
                && !self.unknown.contains_key(*token)
                && newest
                    .get(token.as_str())
                    .is_some_and(|newest| *newest > long_ago)
        });
        let unsure: Vec<String> = unsure.map(|(token, _)| token.clone()).collect();
        if !unsure.is_empty() {
            tokio::time::sleep(ASK_AGAIN).await;
            let again = unsure.iter().map(String::as_str).collect();
            self.ask(again, &mut found, &mut failing).await;
            for token in unsure {
                if self.unknown.len() < MOST_UNKNOWN && found.get(&token) == Some(&None) {
                    self.unknown.insert(token, Instant::now());
                }
            }
        }
        (found, failing)
    }

    async fn ask(&self, mut tokens: Vec<&str>, found: &mut Found, failing: &mut HashSet<String>) {
        let started = Instant::now();
        let most = self.options.retry.min(self.options.patience / 3);
        let mut backoff = Backoff::new(most / 100, most);
        loop {
            let mut open = vec![];
            for token in tokens {
                match self.context.teams.by_token_to_store(token).await {
                    Ok(team) => {
                        found.insert(token.to_owned(), team.as_deref().map(planned));
                    }
                    Err(error) => {
                        COUNTERS.error("teams");
                        tracing::warn!(
                            cause = error.reason(),
                            "cannot look up a project, trying again"
                        );
                        open.push(token);
                    }
                }
            }
            if open.is_empty() {
                return;
            }
            if started.elapsed() >= self.options.patience && self.postgres_answers().await {
                tracing::error!(
                    projects = open.len(),
                    "events are set aside, because their project cannot be looked up"
                );
                for token in open {
                    found.remove(token);
                    failing.insert(token.to_owned());
                }
                return;
            }
            tokio::time::sleep(backoff.delay()).await;
            tokens = open;
        }
    }

    /// Does a step for one project. `None`: it keeps failing, though Postgres answers,
    /// so its events have to wait elsewhere. If all of Postgres is away, the log is the
    /// better place to wait. Without `patience` it is tried once.
    pub async fn try_for<T, E: Cause>(
        &self,
        step: &'static str,
        project: ProjectId,
        patience: Option<Duration>,
        mut attempt: impl AsyncFnMut() -> Result<T, E>,
    ) -> Option<T> {
        let started = Instant::now();
        let most = self.options.retry.min(self.options.patience / 3);
        let mut backoff = Backoff::new((most / 100).min(Duration::from_millis(500)), most);
        loop {
            let cause = match attempt().await {
                Ok(value) => return Some(value),
                Err(error) => error.reason(),
            };
            COUNTERS.error(step);
            let project = project.0;
            tracing::warn!(step, project, cause, "a step for one project fails");
            let patience = patience?;
            if started.elapsed() >= patience && self.postgres_answers().await {
                tracing::error!(step, project, cause, "its events are set aside");
                return None;
            }
            tokio::time::sleep(backoff.delay()).await;
        }
    }

    async fn postgres_answers(&self) -> bool {
        let answer = sqlx::query("SELECT 1").execute(&self.context.postgres);
        answer.await.is_ok()
    }
}

/// The first record that only a newer version of this server can read: its index, its
/// offset and its version.
pub fn newer(entries: &[Entry]) -> Option<(usize, Offset, u8)> {
    entries.iter().enumerate().find_map(|(index, entry)| {
        let Entry::Record(Record { offset, payload }) = entry else {
            return None;
        };
        // Only the first byte, which has the version.
        match CapturedEvent::decode(&payload[..payload.len().min(1)]) {
            Err(RecordError::UnknownVersion(version)) => Some((index, *offset, version)),
            _ => None,
        }
    })
}

/// Whether the log has all of these records, and will hand them out again.
async fn is_in_log(log: &dyn DurableLog, file: &parked::File) -> Result<bool, LogError> {
    for record in Parked::records(file)? {
        let offset = record.offset;
        // Another log can have other records there.
        if !log.bounds(Stream::Events).await?.contains(&offset) {
            return Ok(false);
        }
        let batch = log
            .read(Stream::Events, offset, Some(offset + 1), 1)
            .await?;
        let same = batch.entries.first().is_some_and(|entry| {
            let Entry::Record(found) = entry else {
                return false;
            };
            let found = CapturedEvent::decode(&found.payload).and_then(|event| event.encode());
            found.is_ok_and(|found| found == record.payload)
        });
        if !same {
            return Ok(false);
        }
    }
    Ok(true)
}

fn planned(team: &Team) -> PlannedTeam {
    PlannedTeam {
        id: team.id,
        project_id: team.project_id,
        rules: Rules {
            anonymize_ips: team.anonymize_ips,
            person_processing_opt_out: team.person_processing_opt_out,
            cookieless_enabled: team.cookieless_enabled,
            drop_events_older_than_seconds: team.drop_events_older_than_seconds,
            filter: EventFilter::parse(&team.settings[event_filter::SETTING]),
            timezone: team.timezone.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exceptions_do_not_wait_for_a_clock_that_was_set_back() {
        let patience = Duration::from_secs(300);
        for (seconds, expected) in [
            (0, false),
            (299, false),
            (300, true),
            (-5, false),
            (-61, true),
        ] {
            let waited = chrono::Duration::seconds(seconds);
            assert_eq!(is_over(waited, patience), expected, "{seconds}");
        }
    }
}
