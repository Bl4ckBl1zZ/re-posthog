//! From the log to ClickHouse, one batch at a time.
//!
//! The order of the steps makes a crash at any point harmless. `prepare` fixes which
//! records belong to the batch, and the [`Plan`] what is decided about them. All
//! later steps can be repeated: persons and ClickHouse know the batch by its token,
//! and the rest sets values that do not depend on what was there. `commit` comes last.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use app_core::context::Context;
use app_core::event::{CapturedEvent, LogRecord};
use app_core::ids::{ProjectId, TeamId};
use app_core::live::LiveEvent;
use app_core::log::{Consumer as Name, Entry, LogError, Offset, Start, Stream, batch_token};
use app_core::persons::{
    GroupChange, MergeRefusal, PersonChange, PersonMode, PersonResult, Properties, person_uuid,
};
use chrono::{DateTime, Utc};
use serde_json::json;
use tokio::time::Instant;

use crate::cookieless::{self, Visit};
use crate::definitions::Definitions;
use crate::json::{Object, clean};
use crate::metrics::COUNTERS;
use crate::plan::{Plan, PlanFile, PlannedTeam};
use crate::retry::until_done;
use crate::rows::{self, Row, Rows};
use crate::rules::{self, Built, Rules, Skip, Surroundings};
use crate::warnings::Warnings;
use crate::window::{COOKIELESS, Window, key};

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
    /// Longest wait between two attempts.
    pub retry: Duration,
    /// Time for one insert. Grows with each attempt.
    pub insert_timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(5),
            gather: Duration::from_millis(100),
            batch_bytes: 8 << 20,
            batch_events: 10_000,
            insert_bytes: 32 << 20,
            retry: Duration::from_secs(30),
            insert_timeout: Duration::from_secs(60),
        }
    }
}

/// Work without a pause before other tasks get a turn.
const EVENTS_PER_TURN: usize = 100;

pub struct Consumer {
    context: Context,
    options: Options,
    window: Window,
    definitions: Definitions,
    plan_file: PlanFile,
    /// Known group types. The index of a type never changes.
    group_types: HashMap<ProjectId, HashMap<String, Option<u8>>>,
    /// Start of the last batch.
    last: Option<Instant>,
}

/// A readable record of the batch.
struct Event {
    index: usize,
    captured: CapturedEvent,
}

/// An event on its way to its row.
struct Pending {
    team: TeamId,
    captured: Small,
    built: Built,
}

/// What is still needed of the record.
struct Small {
    uuid: uuid::Uuid,
    received_at: DateTime<Utc>,
    historical_migration: bool,
}

impl Consumer {
    /// Waits until the log and ClickHouse answer.
    pub async fn open(context: Context, options: Options) -> Self {
        let retry = options.retry;
        // The replay consumer comes later. Until then its records must stay.
        for stream in [Stream::Events, Stream::Replay] {
            until_done("register", retry, async |_| {
                context
                    .log
                    .register(stream, Name::Ingest, Start::Oldest)
                    .await
            })
            .await;
        }
        let mut window = Window::new(context.config.cache_bytes / 4);
        until_done("window", retry, async |_| {
            window.load(&context.clickhouse).await
        })
        .await;
        tracing::info!(events = window.len(), "ingestion starts");
        Self {
            plan_file: PlanFile::new(&context.config.data_dir.join("ingest")),
            context,
            options,
            window,
            definitions: Definitions::default(),
            group_types: HashMap::new(),
            last: None,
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
        let (range, entries) = match position.prepared {
            Some(end) => (start..end, self.read(start..end).await),
            None => match self.next(start).await {
                Ok(next) => next,
                Err(error) => {
                    COUNTERS.error("read");
                    tracing::warn!(%error, "cannot prepare a batch");
                    tokio::time::sleep(retry / 30).await;
                    return;
                }
            },
        };
        let started = Instant::now();
        self.process(range, entries, position.prepared.is_some())
            .await;
        COUNTERS
            .last_batch_ms
            .store(started.elapsed().as_millis() as u64, Relaxed);
        COUNTERS.batches.fetch_add(1, Relaxed);
    }

    /// Waits for records and prepares a batch of them.
    async fn next(&mut self, start: Offset) -> Result<(Range<Offset>, Vec<Entry>), LogError> {
        let log = &self.context.log;
        log.wait_for(Stream::Events, start).await?;
        let waiting = log.bounds(Stream::Events).await?.end - start;
        if waiting < self.options.batch_events as u64 {
            let gathered = Instant::now() + self.options.gather;
            let due = self
                .last
                .map_or(gathered, |last| last + self.options.interval);
            // A large backlog of large events is seen one batch later.
            tokio::time::sleep_until(due.max(gathered)).await;
        }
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
        log.prepare(Stream::Events, Name::Ingest, batch.next)
            .await?;
        Ok((start..batch.next, batch.entries))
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

    async fn process(&mut self, range: Range<Offset>, entries: Vec<Entry>, is_repeat: bool) {
        let context = self.context.clone();
        let retry = self.options.retry;
        let token = batch_token(&*context.log, Stream::Events, range.clone());
        let mut warnings = Warnings::default();
        let mut events = vec![];
        let mut unreadable = vec![];
        let mut lost = vec![];
        for (index, entry) in entries.into_iter().enumerate() {
            match entry {
                Entry::Record(record) => match CapturedEvent::decode(&record.payload) {
                    Ok(captured) => events.push(Event { index, captured }),
                    Err(error) => {
                        tracing::error!(offset = record.offset, %error, "unreadable record");
                        unreadable.push(record);
                    }
                },
                Entry::Lost { offsets, reason } => {
                    tracing::error!(?offsets, reason, "the log lost records");
                    lost.push(offsets);
                }
            }
        }

        // 1. Decide, and keep the decisions.
        let mut plan = None;
        if is_repeat {
            tracing::info!(?range, "finishing a batch from before the restart");
            let load = async |_| self.plan_file.load(&token).await;
            plan = until_done("plan", retry, load).await;
        }
        let mut plan = match plan {
            Some(plan) => {
                self.remember(&events, &plan);
                plan
            }
            None => {
                let plan = self.decide(&events).await;
                until_done("plan", retry, async |_| {
                    self.plan_file.save(&token, &plan).await
                })
                .await;
                plan
            }
        };
        // All times come from the records, so that a repeat has the same.
        let last = events.last().map(|event| event.captured.received_at);
        let day = last.unwrap_or(DateTime::UNIX_EPOCH);
        for record in unreadable {
            self.keep(record.offset, &record.payload).await;
            let sample = json!({ "offset": record.offset });
            warnings.add(None, Skip::Unreadable.name(), day, 1, sample);
            COUNTERS.skipped(Skip::Unreadable.name());
        }
        for offsets in lost {
            let count = offsets.end - offsets.start;
            COUNTERS.records_lost.fetch_add(count, Relaxed);
            let sample = json!({ "first": offsets.start, "end": offsets.end });
            warnings.add(None, "lost_records", day, count, sample);
        }

        // 2. Work out the rows and the changes to persons and groups.
        let mut pending: Vec<Pending> = vec![];
        let mut changes: BTreeMap<TeamId, Vec<PersonChange>> = BTreeMap::new();
        let mut groups: BTreeMap<TeamId, Vec<GroupChange>> = BTreeMap::new();
        for (n, Event { index, captured }) in events.into_iter().enumerate() {
            if n % EVENTS_PER_TURN == EVENTS_PER_TURN - 1 {
                tokio::task::yield_now().await;
            }
            let team = plan.teams.get(&captured.token).and_then(Option::as_ref);
            if let Some(skip) = plan.skipped.get(&index) {
                COUNTERS.skipped(skip.name());
                if *skip != Skip::Duplicate {
                    let team = team.map(|team| team.id);
                    let sample = json!({ "uuid": captured.uuid });
                    warnings.add(team, skip.name(), captured.received_at, 1, sample);
                }
                continue;
            }
            let Some(team) = team else {
                continue;
            };
            let json = clean(captured.properties.get());
            let properties = Object::parse(&json).unwrap_or_default();
            let types = self.index_groups(&captured, &properties, team).await;
            let around = Surroundings {
                rules: &team.rules,
                geoip: &*context.geoip,
                group_types: &types,
                cookieless: plan.cookieless.get(&index),
            };
            let group = properties
                .text("$group_type")
                .and_then(|kind| *types.get(&kind)?);
            let definitions = &mut self.definitions;
            let mut built = rules::build(&captured, properties, &around, |properties| {
                let (name, at) = (rules::event_name(&captured), captured.received_at);
                definitions.add(team.project_id, name, group, at, properties);
            });
            for notice in &built.notices {
                let sample = json!({ "uuid": captured.uuid });
                warnings.add(Some(team.id), notice, captured.received_at, 1, sample);
            }
            if let Some(change) = built.change.take() {
                changes.entry(team.id).or_default().push(change);
            }
            groups
                .entry(team.id)
                .or_default()
                .extend(built.group.take());
            pending.push(Pending {
                team: team.id,
                captured: Small {
                    uuid: captured.uuid,
                    received_at: captured.received_at,
                    historical_migration: captured.historical_migration,
                },
                built,
            });
        }

        // 3. Persons, with one call per team.
        let mut persons: HashMap<TeamId, std::vec::IntoIter<PersonResult>> = HashMap::new();
        for (team, changes) in changes {
            let results = until_done("persons", retry, async |_| {
                let results = context.persons.apply(team, &token, changes.clone()).await?;
                if results.len() == changes.len() {
                    return Ok(results);
                }
                Err(app_core::error::ApiError::internal(
                    "wrong number of results",
                ))
            })
            .await;
            persons.insert(team, results.into_iter());
        }
        for (team, changes) in groups {
            if !changes.is_empty() {
                until_done("groups", retry, async |_| {
                    context.persons.apply_groups(team, changes.clone()).await
                })
                .await;
            }
        }

        // 4. ClickHouse.
        let stored = self
            .insert(&token, &mut plan, pending, persons, &mut warnings)
            .await;

        // 5. What can be repeated.
        let postgres = &context.postgres;
        until_done("definitions", retry, async |_| {
            self.definitions.save(postgres).await
        })
        .await;
        until_done("warnings", retry, async |_| {
            warnings.save(postgres, &token).await
        })
        .await;
        until_done("cookieless", retry, async |_| {
            cookieless::save(postgres, &token, &plan.visitors).await
        })
        .await;
        until_done("commit", retry, async |_| {
            context
                .log
                .commit(Stream::Events, Name::Ingest, range.end)
                .await
        })
        .await;
        COUNTERS.events_stored.fetch_add(stored, Relaxed);
        COUNTERS.last_batch_events.store(stored, Relaxed);
        if let Some(last) = last {
            COUNTERS.finished_at.store(last.timestamp_millis(), Relaxed);
        }
    }

    /// Finds the teams, and which events are not stored.
    async fn decide(&mut self, events: &[Event]) -> Plan {
        let mut plan = Plan::default();
        let mut visits = vec![];
        let retry = self.options.retry;
        for (n, Event { index, captured }) in events.iter().enumerate() {
            if n % EVENTS_PER_TURN == EVENTS_PER_TURN - 1 {
                tokio::task::yield_now().await;
            }
            if !plan.teams.contains_key(&captured.token) {
                let teams = &self.context.teams;
                let team = until_done("teams", retry, async |_| {
                    teams.by_token(&captured.token).await
                })
                .await;
                let team = team.map(|team| PlannedTeam {
                    id: team.id,
                    project_id: team.project_id,
                    rules: Rules {
                        anonymize_ips: team.anonymize_ips,
                        person_processing_opt_out: team.person_processing_opt_out,
                        cookieless_enabled: team.cookieless_enabled,
                        drop_events_older_than_seconds: team.drop_events_older_than_seconds,
                        timezone: team.timezone.clone(),
                    },
                });
                plan.teams.insert(captured.token.clone(), team);
            }
            let Some(team) = plan.teams.get(&captured.token).and_then(Option::as_ref) else {
                plan.skipped.insert(*index, Skip::UnknownToken);
                continue;
            };
            let json = clean(captured.properties.get());
            let properties = Object::parse(&json).unwrap_or_default();
            let mut skip = rules::skip(captured, &properties, &team.rules);
            let is_cookieless = rules::is_cookieless(&properties);
            let mut visit = None;
            if skip.is_none() && is_cookieless {
                match Visit::read(*index, team.id, captured, &properties, &team.rules) {
                    Ok(found) => visit = Some(found),
                    Err(reason) => skip = Some(reason),
                }
            }
            if skip.is_none() && !self.window.insert(event_key(team.id, captured)) {
                skip = Some(Skip::Duplicate);
            }
            match skip {
                Some(skip) => {
                    plan.skipped.insert(*index, skip);
                }
                None => visits.extend(visit),
            }
        }
        let postgres = &self.context.postgres;
        let assign = async |_| cookieless::assign(postgres, &visits).await;
        (plan.cookieless, plan.visitors) = until_done("cookieless", retry, assign).await;
        plan
    }

    /// The window does not have the events of a batch that was planned before.
    fn remember(&mut self, events: &[Event], plan: &Plan) {
        for Event { index, captured } in events {
            if let Some(Some(team)) = plan.teams.get(&captured.token)
                && !plan.skipped.contains_key(index)
            {
                self.window.insert(event_key(team.id, captured));
            }
        }
    }

    /// The index of each group type of this event, made if there is room.
    async fn index_groups(
        &mut self,
        event: &CapturedEvent,
        properties: &Object<'_>,
        team: &PlannedTeam,
    ) -> HashMap<String, Option<u8>> {
        let mut found = HashMap::new();
        for kind in rules::group_types(event, properties, &team.rules) {
            let known = self
                .group_types
                .get(&team.project_id)
                .and_then(|types| types.get(&kind));
            let index = match known {
                Some(index) => *index,
                None => {
                    let persons = &self.context.persons;
                    let index = until_done("group types", self.options.retry, async |_| {
                        persons.group_index(team.project_id, &kind).await
                    })
                    .await;
                    // A client can make up any number of names that get no index.
                    if index.is_some() {
                        let types = self.group_types.entry(team.project_id).or_default();
                        types.insert(kind.clone(), index);
                    }
                    index
                }
            };
            found.insert(kind, index);
        }
        found
    }

    /// Keeps a record that this version cannot read.
    async fn keep(&self, offset: Offset, payload: &[u8]) {
        let directory = self
            .context
            .config
            .data_dir
            .join("ingest")
            .join("unreadable");
        let path = directory.join(format!("{}-{offset}", self.context.log.log_id()));
        until_done("unreadable", self.options.retry, async |_| {
            tokio::fs::create_dir_all(&directory).await?;
            let file = tokio::fs::File::create(&path).await?;
            let mut file = tokio::io::BufWriter::new(file);
            tokio::io::AsyncWriteExt::write_all(&mut file, payload).await?;
            tokio::io::AsyncWriteExt::flush(&mut file).await?;
            file.get_ref().sync_all().await
        })
        .await;
    }

    /// Stores the rows, normally in one insert. Returns their number.
    async fn insert(
        &self,
        token: &str,
        plan: &mut Plan,
        pending: Vec<Pending>,
        mut persons: HashMap<TeamId, std::vec::IntoIter<PersonResult>>,
        warnings: &mut Warnings,
    ) -> u64 {
        let count = pending.len();
        let is_split = !plan.splits.is_empty();
        let mut rows = Rows::default();
        let mut insert = 0;
        let mut person_json = PersonJson::default();
        let live = self.context.live.has_readers();
        let mut live_events = vec![];
        for (
            n,
            Pending {
                team,
                captured,
                built,
            },
        ) in pending.into_iter().enumerate()
        {
            if n % EVENTS_PER_TURN == EVENTS_PER_TURN - 1 {
                tokio::task::yield_now().await;
            }
            // One token must always mean the same rows. So where an insert ends is kept
            // before it is sent, and later attempts follow that.
            let ends_here = match plan.splits.get(insert) {
                Some(split) => *split == n,
                None => rows.count > 0 && rows.len() > self.options.insert_bytes,
            };
            if ends_here {
                if plan.splits.len() == insert {
                    plan.splits.push(n);
                    let save = async |_| self.plan_file.save(token, plan).await;
                    until_done("plan", self.options.retry, save).await;
                }
                self.send(std::mem::take(&mut rows), &format!("{token}/{insert}"))
                    .await;
                insert += 1;
            }
            let person = if built.has_person {
                persons.get_mut(&team).and_then(Iterator::next)
            } else {
                None
            };
            let person = person.unwrap_or_else(|| nobody(team, &built.distinct_id));
            let refused = person.refused.map(|refusal| match refusal {
                MergeRefusal::IllegalId => "cannot_merge_with_illegal_distinct_id",
                MergeRefusal::SourceIdentified => "cannot_merge_already_identified",
            });
            let too_large = person
                .too_large
                .then_some("person_properties_size_violation");
            for kind in refused.into_iter().chain(too_large) {
                let sample = json!({ "uuid": captured.uuid });
                warnings.add(Some(team), kind, captured.received_at, 1, sample);
            }
            let opted_out = built.person_opt_out && person.mode == PersonMode::ForceUpgrade;
            let mode = if opted_out {
                PersonMode::Propertyless
            } else {
                person.mode
            };
            rows.push(&Row {
                team_id: team,
                uuid: captured.uuid,
                event: &built.event,
                distinct_id: &built.distinct_id,
                timestamp: built.timestamp,
                received_at: captured.received_at,
                properties: &built.properties,
                elements_chain: &built.elements_chain,
                person_id: person.person_id,
                person_created_at: person.created_at,
                person_properties: match mode {
                    PersonMode::Full => person_json.text(&person.properties, &built.set),
                    PersonMode::Propertyless | PersonMode::ForceUpgrade => "{}",
                },
                person_mode: mode,
                groups: &built.groups,
                session_id: &built.session_id,
                historical_migration: captured.historical_migration,
            });
            if live {
                live_events.push(LiveEvent {
                    team_id: team,
                    uuid: captured.uuid,
                    event: built.event.into(),
                    distinct_id: built.distinct_id.into(),
                    timestamp: built.timestamp,
                    properties: built.properties.into(),
                });
            }
        }
        let is_split = is_split || insert > 0;
        let last = if is_split {
            format!("{token}/{insert}")
        } else {
            token.into()
        };
        self.send(rows, &last).await;
        for event in live_events {
            self.context.live.send(event);
        }
        count as u64
    }

    async fn send(&self, rows: Rows, token: &str) {
        if rows.count == 0 {
            return;
        }
        let data = rows.finish();
        COUNTERS.last_batch_bytes.store(data.len() as u64, Relaxed);
        // The same data until it works, whatever the error is: a part may be stored.
        until_done("clickhouse", self.options.retry, async |attempt| {
            let timeout = self.options.insert_timeout * (attempt + 1).min(10);
            rows::insert(&self.context.clickhouse, data.clone(), token, timeout).await
        })
        .await;
    }
}

fn event_key(team: TeamId, event: &CapturedEvent) -> crate::window::Key {
    let name = rules::event_name(event);
    let distinct_id = match event.distinct_id.as_str() {
        COOKIELESS => COOKIELESS.into(),
        other => other.replace('\0', "\u{fffd}"),
    };
    key(team, event.timestamp, name, &distinct_id, event.uuid)
}

/// For an event whose person is not looked up.
fn nobody(team: TeamId, distinct_id: &str) -> PersonResult {
    PersonResult {
        person_id: person_uuid(team, distinct_id),
        // PostHog's mark for a person that does not exist.
        created_at: DateTime::from_timestamp(5, 0).unwrap_or_default(),
        properties: Arc::default(),
        mode: PersonMode::Propertyless,
        refused: None,
        too_large: false,
    }
}

/// Many events of a batch have the same person, so the last text is used again.
#[derive(Default)]
struct PersonJson {
    of: Option<Arc<Properties>>,
    text: String,
}

impl PersonJson {
    fn text(&mut self, person: &Arc<Properties>, set: &Properties) -> &str {
        let has_all = set
            .iter()
            .all(|(key, value)| person.get(key) == Some(value));
        if !has_all {
            self.of = None;
            self.text = rules::person_json(person, set);
        } else if !self.of.as_ref().is_some_and(|of| Arc::ptr_eq(of, person)) {
            self.of = Some(person.clone());
            self.text = rules::person_json(person, &Properties::new());
        }
        &self.text
    }
}
