//! What happens to one batch between `prepare` and `commit`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use app_core::error::ApiError;
use app_core::event::{CapturedEvent, LogRecord, RecordError};
use app_core::ids::{ProjectId, TeamId};
use app_core::live::LiveEvent;
use app_core::log::{Entry, Offset, Record};
use app_core::persons::{
    GroupChange, MergeRefusal, PersonChange, PersonMode, PersonResult, Properties, Room,
    person_uuid,
};
use chrono::{DateTime, Utc};
use futures::{StreamExt, TryStreamExt};
use serde_json::json;

use crate::consumer::Consumer;
use crate::cookieless::{self, Visit};
use crate::files;
use crate::json::{Object, clean};
use crate::metrics::COUNTERS;
use crate::parked::Kind;
use crate::plan::{Plan, PlannedTeam};
use crate::retry::{Cause, json_cause, until_done};
use crate::rows::{self, Row, Rows, live_version};
use crate::rules::{self, Built, Skip, Surroundings};
use crate::warnings::Warnings;
use crate::window::{COOKIELESS, Key, key, other_day};

/// Work without a pause before other tasks get a turn.
const EVENTS_PER_TURN: usize = 100;
/// Teams that are remembered as marked.
const MOST_MARKED: usize = 100_000;
/// Lookups of persons at the same time.
const LOOKUPS: usize = 4;
/// From this repeat of the same batch on, so with the third start, less of it is in memory at a
/// time.
const MANY_REPEATS: u32 = 2;

/// Events that are stored together.
pub struct Batch {
    pub token: String,
    /// The batch of the log that the events come from. Another one for parked events.
    pub log_token: String,
    pub entries: Vec<Entry>,
    /// It may have been started before.
    pub is_repeat: bool,
    /// For events that were set aside: their project.
    pub found: Option<Found>,
    /// They are exceptions that waited for their source maps: whether that was long enough.
    pub waited: Option<bool>,
}

/// By API token. `None`: no team has it.
pub type Found = BTreeMap<String, Option<PlannedTeam>>;

/// Events that the window did not have before.
type Fresh = Vec<(TeamId, Key)>;

/// A readable record of the batch.
pub struct Event {
    pub offset: Offset,
    pub captured: CapturedEvent,
}

/// An event on its way to its row.
struct Pending {
    offset: Offset,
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

/// Everything that the rows are made of.
#[derive(Default)]
struct Ready {
    pending: Vec<Pending>,
    /// For the events that have a change, in their order.
    persons: HashMap<TeamId, std::vec::IntoIter<PersonResult>>,
    /// Known persons of the events that only read them, by distinct id.
    read: HashMap<TeamId, HashMap<String, PersonResult>>,
}

/// What a project needs from Postgres for its events.
struct Wanted {
    project: ProjectId,
    changes: Vec<PersonChange>,
    groups: Vec<GroupChange>,
    read: BTreeSet<String>,
}

/// What was asked about group types in this batch.
#[derive(Default)]
struct Asked {
    /// Not known later: a client can make up any number of names that get no index.
    no_room: HashSet<(ProjectId, String)>,
    listed: HashSet<ProjectId>,
}

impl Consumer {
    /// Everything but the commit. Returns the number of events that are stored. `None`:
    /// their project still fails, or their source maps are not loaded yet. Only for events
    /// that were set aside, and nothing has happened then.
    pub async fn process(&mut self, batch: Batch) -> Option<u64> {
        let Batch {
            token,
            log_token,
            entries,
            is_repeat,
            found,
            waited,
        } = batch;
        let retry = self.options.retry;
        self.is_careful = is_repeat && self.is_stuck(&token).await;
        let is_parked = found.is_some();
        let mut events = vec![];
        let mut unreadable = vec![];
        let mut lost = vec![];
        for entry in entries {
            match entry {
                Entry::Record(record) => match CapturedEvent::decode(&record.payload) {
                    Ok(captured) => events.push(Event {
                        offset: record.offset,
                        captured,
                    }),
                    Err(error) => {
                        // The text of the error can quote a value.
                        let cause = match &error {
                            RecordError::Json(error) => json_cause(error),
                            other => other.to_string(),
                        };
                        tracing::error!(offset = record.offset, cause, "unreadable record");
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
            let load = async |_| self.plan_file.load(&token).await;
            plan = until_done("plan", retry, load).await;
        }
        // Some of it may be stored already, and must come out the same. So nothing more waits.
        let is_again = plan.is_some();
        let (mut plan, mut fresh) = match plan {
            Some(plan) => {
                let fresh = self.remember(&events, &plan);
                (plan, fresh)
            }
            // The projects of an unfinished batch are only in its plan.
            None if is_repeat && is_parked => return None,
            None => {
                let (plan, fresh) = self.decide(&events, found).await;
                self.save_plan(&token, &plan).await;
                (plan, fresh)
            }
        };
        // After the plan, so that a repeat does not store them as well.
        self.park(&token, &events, &plan).await;

        // 2. Work out the rows, and change persons and groups.
        let (ready, mut failing, waiting) = self
            .work(
                &log_token,
                &events,
                &plan,
                (!is_parked).then_some(self.options.patience),
                (!is_again).then_some(waited),
            )
            .await;
        if waited.is_some() && !waiting.is_empty() {
            failing.extend(ready.pending.iter().map(|one| one.team));
        }
        if !failing.is_empty() || !waiting.is_empty() {
            if waited.is_some() || (is_parked && !failing.is_empty()) {
                for (_, key) in fresh {
                    self.window.remove(&key);
                }
                until_done("plan", retry, async |_| self.plan_file.clear().await).await;
                return None;
            }
            self.set_aside(&failing, &events, &mut plan, &mut fresh);
            self.let_wait(&waiting, &events, &mut plan, &mut fresh);
            self.save_plan(&token, &plan).await;
            self.park(&token, &events, &plan).await;
        }

        // 3. What is not stored. All times come from the records or the plan, so that a
        // repeat has the same.
        let mut warnings = Warnings::default();
        let last = events.last().map(|event| event.captured.received_at);
        let day = last.unwrap_or(plan.decided_at);
        for record in unreadable {
            let sample = json!({ "offset": record.offset });
            warnings.add(None, Skip::Unreadable.name(), day, 1, sample);
            COUNTERS.skipped(Skip::Unreadable.name());
            self.keep(record).await;
        }
        for offsets in lost {
            let count = offsets.end - offsets.start;
            COUNTERS.records_lost.fetch_add(count, Relaxed);
            let sample = json!({ "first": offsets.start, "end": offsets.end });
            warnings.add(None, "lost_records", day, count, sample);
        }
        for Event { offset, captured } in &events {
            let Some(skip) = plan.skipped.get(offset) else {
                continue;
            };
            COUNTERS.skipped(skip.name());
            if *skip != Skip::Duplicate {
                let team = plan.teams.get(&captured.token).and_then(Option::as_ref);
                let sample = sample(captured);
                let team = team.map(|team| team.id);
                warnings.add(team, skip.name(), captured.received_at, 1, sample);
            }
        }
        drop(events);

        // 4. ClickHouse.
        let teams: BTreeSet<TeamId> = ready.pending.iter().map(|one| one.team).collect();
        let stored = self
            .insert(&token, &mut plan, ready, &mut warnings, is_repeat)
            .await;
        self.mark(&teams).await;

        // 5. What can be repeated.
        let postgres = &self.context.postgres;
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
        COUNTERS.events_stored.fetch_add(stored, Relaxed);
        Some(stored)
    }

    /// Counts the repeats of a batch. Whether there were many: then something in it may need more
    /// memory than there is.
    async fn is_stuck(&self, token: &str) -> bool {
        let count = match self.plan_file.count_repeat(token).await {
            Ok(count) => count,
            Err(error) => {
                // The batch can go on without it.
                tracing::warn!(
                    cause = error.reason(),
                    "cannot count how often a batch began"
                );
                return false;
            }
        };
        let is_stuck = count >= MANY_REPEATS;
        if is_stuck {
            tracing::error!(
                starts = u64::from(count) + 1,
                "the server was started again and again before these events were stored, so it goes \
                 on with less in memory. If it was killed for lack of memory and this does not \
                 help, give it more until they are stored"
            );
        }
        is_stuck
    }

    /// Marks teams that have their first events. Only for the setup pages, so if it
    /// fails, the next batch of the team does it.
    async fn mark(&mut self, teams: &BTreeSet<TeamId>) {
        let new = teams.iter().filter(|team| !self.marked.contains(team));
        let new: Vec<TeamId> = new.copied().collect();
        if new.is_empty() {
            return;
        }
        let mark = sqlx::query(
            "UPDATE teams SET ingested_event = true WHERE id = ANY($1) AND NOT ingested_event",
        )
        .bind(&new)
        .execute(&self.context.postgres);
        if let Err(error) = mark.await {
            COUNTERS.error("first events");
            tracing::warn!(cause = error.reason(), "cannot mark teams that have events");
            return;
        }
        if self.marked.len() > MOST_MARKED {
            self.marked.clear();
        }
        self.marked.extend(new);
    }

    async fn save_plan(&self, token: &str, plan: &Plan) {
        until_done("plan", self.options.retry, async |_| {
            self.plan_file.save(token, plan).await
        })
        .await;
    }

    /// Works out all rows. Persons and groups are changed on the way, with one call
    /// each per team. Also returns the teams for which that fails, and the exceptions whose
    /// source maps are not loaded yet. `waited` as in [`Batch`], or `None` if none may wait.
    async fn work(
        &mut self,
        log_token: &str,
        events: &[Event],
        plan: &Plan,
        mut patience: Option<Duration>,
        waited: Option<Option<bool>>,
    ) -> (Ready, BTreeSet<TeamId>, BTreeSet<Offset>) {
        let geoip = self.context.geoip.clone();
        let persons = self.context.persons.clone();
        // After one project had all the time, the others can have less: it is probably
        // the same cause, and the rest of the batch waits.
        let less = patience.map(|patience| patience / 10);
        let mut failing = BTreeSet::new();
        let mut ready = Ready::default();
        let mut wanted: BTreeMap<TeamId, Wanted> = BTreeMap::new();
        let mut asked = Asked::default();
        for (n, Event { offset, captured }) in events.iter().enumerate() {
            if n % EVENTS_PER_TURN == EVENTS_PER_TURN - 1 {
                tokio::task::yield_now().await;
            }
            if plan.skipped.contains_key(offset)
                || plan.parked.contains(offset)
                || plan.waiting.contains(offset)
            {
                continue;
            }
            let Some(Some(team)) = plan.teams.get(&captured.token) else {
                continue;
            };
            if failing.contains(&team.id) {
                continue;
            }
            let json = clean(captured.properties.get());
            let mut properties = Object::parse(&json).unwrap_or_default();
            let changes = app_ai::enrich::changes(&captured.event, |key| properties.get(key));
            for (key, json) in changes {
                match json {
                    Some(json) => properties.set_raw(key, json),
                    None => properties.remove(&key),
                }
            }
            let kinds = rules::group_types(captured, &properties, &team.rules);
            let may_add = !rules::only_reads(captured);
            let types = self
                .index_groups(team.project_id, kinds, may_add, &mut asked, patience)
                .await;
            let Some(types) = types else {
                failing.insert(team.id);
                patience = less;
                continue;
            };
            let around = Surroundings {
                rules: &team.rules,
                geoip: &*geoip,
                group_types: &types,
                cookieless: plan.cookieless.get(offset),
            };
            let group = properties
                .text("$group_type")
                .and_then(|kind| *types.get(&kind)?);
            let definitions = &mut self.definitions;
            definitions.arrived(team.id);
            let mut built = rules::build(captured, properties, &around, |properties| {
                let (name, at) = (rules::event_name(captured), captured.received_at);
                definitions.add(team.project_id, name, group, at, properties);
            });
            let wanted = wanted.entry(team.id).or_insert_with(|| Wanted {
                project: team.project_id,
                changes: vec![],
                groups: vec![],
                read: BTreeSet::new(),
            });
            wanted.changes.extend(built.change.take());
            wanted.groups.extend(built.group.take());
            if built.reads_person {
                wanted.read.insert(built.distinct_id.clone());
            }
            ready.pending.push(Pending {
                offset: *offset,
                team: team.id,
                captured: Small {
                    uuid: captured.uuid,
                    received_at: captured.received_at,
                    historical_migration: captured.historical_migration,
                },
                built,
            });
        }

        let tokens = plan.teams.iter();
        let tokens = tokens.filter_map(|(token, team)| Some((team.as_ref()?.id, &**token)));
        let may_wait: BTreeSet<TeamId> = tokens
            .filter(|(_, token)| match waited {
                Some(Some(is_over)) => !is_over,
                _ => self.may_wait(token),
            })
            .map(|(team, _)| team)
            .collect();
        let may_wait = waited.is_some().then_some(may_wait);
        let mut waiting = self
            .group_errors(
                &mut ready.pending,
                &wanted,
                &mut failing,
                patience,
                may_wait,
            )
            .await;
        // What a repeat shows of persons that are changed already stays as it was.
        let mut room = match self.is_careful {
            true => Room::careful(),
            false => Room::default(),
        };
        for (team, wanted) in wanted {
            if failing.contains(&team) {
                continue;
            }
            let Wanted {
                project,
                changes,
                groups,
                read,
            } = wanted;
            let steps = async {
                if !changes.is_empty() {
                    let apply = async || {
                        let (mut room, changes) = (room.clone(), changes.clone());
                        let count = changes.len();
                        let results = persons.apply_within(team, log_token, changes, &mut room);
                        let results = results.await?;
                        if results.len() == count {
                            return Ok((results, room));
                        }
                        Err(ApiError::internal("wrong number of results"))
                    };
                    let done = self.try_for("persons", project, patience, apply).await?;
                    let (results, left) = done;
                    room = left;
                    ready.persons.insert(team, results.into_iter());
                }
                if !read.is_empty() {
                    let look = async || {
                        let mut room = room.clone();
                        let found = self.read_persons(team, &read, &mut room).await?;
                        Ok::<_, ApiError>((found, room))
                    };
                    let done = self.try_for("persons", project, patience, look).await?;
                    let (found, left) = done;
                    room = left;
                    ready.read.insert(team, found);
                }
                if !groups.is_empty() {
                    let apply = async || persons.apply_groups(team, groups.clone()).await;
                    self.try_for("groups", project, patience, apply).await?;
                }
                Some(())
            };
            if steps.await.is_none() {
                failing.insert(team);
                patience = less;
            }
        }
        if !failing.is_empty() {
            ready.pending.retain(|one| !failing.contains(&one.team));
            // They are parked with the others of their project.
            waiting.retain(|_, team| !failing.contains(team));
        }
        (ready, failing, waiting.into_keys().collect())
    }

    /// Gives exceptions their issues. Those that nobody wants to see are left out, and those
    /// whose source maps are not loaded yet, which it returns. `may_wait`: the teams whose
    /// exceptions may do that. `None`: they are loaded here.
    async fn group_errors(
        &mut self,
        pending: &mut Vec<Pending>,
        wanted: &BTreeMap<TeamId, Wanted>,
        failing: &mut BTreeSet<TeamId>,
        patience: Option<Duration>,
        may_wait: Option<BTreeSet<TeamId>>,
    ) -> BTreeMap<Offset, TeamId> {
        let mut waiting = BTreeMap::new();
        let mut found: BTreeMap<TeamId, Vec<usize>> = BTreeMap::new();
        for (at, one) in pending.iter().enumerate() {
            if one.built.event == app_errors::EVENT && !failing.contains(&one.team) {
                found.entry(one.team).or_default().push(at);
            }
        }
        let mut dropped = HashSet::new();
        for (team, places) in found {
            let Some(project) = wanted.get(&team).map(|wanted| wanted.project) else {
                continue;
            };
            let items = places.iter().map(|&at| app_errors::Item {
                uuid: pending[at].captured.uuid,
                timestamp: pending[at].built.timestamp,
                is_historical: pending[at].captured.historical_migration,
                properties: std::mem::take(&mut pending[at].built.properties),
                patience: match &may_wait {
                    None => app_errors::Patience::Here,
                    Some(teams) if teams.contains(&team) => app_errors::Patience::Later,
                    Some(_) => app_errors::Patience::Over,
                },
            });
            let items: Vec<app_errors::Item> = items.collect();
            let work = async || self.errors.process(team, &items).await;
            let outcomes = self.try_for("errors", project, patience, work).await;
            let Some(outcomes) = outcomes else {
                // They are set aside or left out, from the captured event.
                failing.insert(team);
                continue;
            };
            for ((at, item), outcome) in places.into_iter().zip(items).zip(outcomes) {
                let one = &mut pending[at];
                match outcome {
                    app_errors::Outcome::AsItWas => one.built.properties = item.properties,
                    app_errors::Outcome::Stored(properties) => {
                        // Its own properties too, such as the issue and the types.
                        let all = Object::parse(&properties).unwrap_or_default();
                        let (name, at) = (app_errors::EVENT, one.captured.received_at);
                        self.definitions.add(project, name, None, at, &all);
                        one.built.properties = properties;
                    }
                    app_errors::Outcome::Dropped => {
                        COUNTERS.skipped("suppressed_error");
                        dropped.insert(one.offset);
                    }
                    app_errors::Outcome::Waiting => {
                        waiting.insert(one.offset, team);
                    }
                }
            }
        }
        // Exceptions never change a person, so no result is left over.
        pending.retain(|one| !dropped.contains(&one.offset) && !waiting.contains_key(&one.offset));
        waiting
    }

    /// The known persons among these.
    async fn read_persons(
        &self,
        team: TeamId,
        distinct_ids: &BTreeSet<String>,
        room: &mut Room,
    ) -> Result<HashMap<String, PersonResult>, ApiError> {
        let persons = &self.context.persons;
        let look = |id: String| async move {
            let person = persons.person(team, &id).await?;
            Ok::<_, ApiError>((id, person))
        };
        let looks = futures::stream::iter(distinct_ids.iter().cloned().map(look));
        let mut looks = std::pin::pin!(looks.buffered(LOOKUPS));
        let mut found = HashMap::new();
        let before = room.hidden;
        while let Some((id, person)) = looks.try_next().await? {
            let Some(person) = person else {
                continue;
            };
            let size = rules::person_json(&person.properties, &Properties::new()).len();
            let properties = room.show(&Arc::new(person.properties), size);
            let result = PersonResult {
                person_id: person.uuid,
                created_at: person.created_at,
                properties,
                mode: PersonMode::Full,
                refused: None,
                too_large: false,
            };
            found.insert(id, result);
        }
        if room.hidden > before {
            tracing::warn!("too many large persons, so some events do not show theirs");
        }
        Ok(found)
    }

    /// Changes the plan so that these exceptions wait for their source maps.
    fn let_wait(
        &mut self,
        waiting: &BTreeSet<Offset>,
        events: &[Event],
        plan: &mut Plan,
        fresh: &mut Fresh,
    ) {
        for Event { offset, captured } in events {
            let Some(Some(team)) = plan.teams.get(&captured.token) else {
                continue;
            };
            if !waiting.contains(offset) {
                continue;
            }
            // It is decided about again when it is worked off, and is new then.
            let key = event_key(team.id, captured, captured.timestamp);
            let count = fresh.len();
            fresh.retain(|(_, fresh)| *fresh != key);
            if fresh.len() < count {
                self.window.remove(&key);
            }
            plan.waiting.insert(*offset);
            plan.cookieless.remove(offset);
        }
    }

    /// Changes the plan so that all events of these teams are parked, as if their
    /// projects could not be looked up. Nothing of the batch is in ClickHouse yet, or
    /// it was stored before a crash, and then the window has it.
    fn set_aside(
        &mut self,
        teams: &BTreeSet<TeamId>,
        events: &[Event],
        plan: &mut Plan,
        fresh: &mut Fresh,
    ) {
        for Event { offset, captured } in events {
            let team = plan.teams.get(&captured.token).and_then(Option::as_ref);
            if team.is_some_and(|team| teams.contains(&team.id))
                && !plan.skipped.contains_key(offset)
            {
                plan.parked.insert(*offset);
                plan.cookieless.remove(offset);
            }
        }
        // If all of it was stored before a crash, nothing will count these again.
        let is_new = |team| fresh.iter().any(|(fresh, _)| *fresh == team);
        plan.visitors
            .retain(|visitor| !teams.contains(&visitor.team) || !is_new(visitor.team));
        // They are decided about again when they are worked off, and are new then.
        fresh.retain(|(team, key)| {
            let is_kept = !teams.contains(team);
            if !is_kept {
                self.window.remove(key);
            }
            is_kept
        });
    }

    /// Sets the events aside whose project keeps failing. Doing it again changes
    /// nothing.
    async fn park(&mut self, batch: &str, events: &[Event], plan: &Plan) {
        self.put_away(Kind::Parked, batch, events, &plan.parked)
            .await;
        self.put_away(Kind::Waiting, batch, events, &plan.waiting)
            .await;
    }

    async fn put_away(
        &mut self,
        kind: Kind,
        batch: &str,
        events: &[Event],
        which: &BTreeSet<Offset>,
    ) {
        if which.is_empty() {
            return;
        }
        let mut by_token: BTreeMap<&str, Vec<&Event>> = BTreeMap::new();
        for event in events {
            if which.contains(&event.offset) {
                let token = &event.captured.token;
                by_token.entry(token).or_default().push(event);
            }
        }
        for (token, events) in by_token {
            // Not when they arrived: after the ingestion stood still, all are old.
            let since = (kind == Kind::Waiting).then(Utc::now);
            until_done("parked", self.options.retry, async |_| {
                let records = events.iter().map(|event| {
                    let record = event.captured.encode().map_err(std::io::Error::other)?;
                    Ok((event.offset, record))
                });
                let records = records.collect::<std::io::Result<Vec<_>>>()?;
                self.files(kind).add(token, batch, &records, since)
            })
            .await;
            if kind == Kind::Parked && !self.is_postponed(token) {
                self.postpone(token);
            }
        }
    }

    /// Finds the teams, and which events are not stored. Also returns what is new in
    /// the window.
    async fn decide(&mut self, events: &[Event], found: Option<Found>) -> (Plan, Fresh) {
        let mut plan = Plan {
            decided_at: Utc::now(),
            nonce: rand::random(),
            ..Plan::default()
        };
        let mut fresh = vec![];
        let (found, failing) = match found {
            Some(found) => (found, HashSet::new()),
            None => self.find_teams(events).await,
        };
        plan.teams = found;
        let mut visits = vec![];
        let retry = self.options.retry;
        for (n, event) in events.iter().enumerate() {
            let Event { offset, captured } = event;
            if n % EVENTS_PER_TURN == EVENTS_PER_TURN - 1 {
                tokio::task::yield_now().await;
            }
            if failing.contains(&captured.token) {
                plan.parked.insert(*offset);
                continue;
            }
            let Some(team) = plan.teams.get(&captured.token).and_then(Option::as_ref) else {
                plan.skipped.insert(*offset, Skip::UnknownToken);
                continue;
            };
            let json = clean(captured.properties.get());
            let properties = Object::parse(&json).unwrap_or_default();
            let mut skip = rules::skip(captured, &properties, &team.rules);
            let is_cookieless = rules::is_cookieless(&properties);
            let mut visit = None;
            if skip.is_none() && is_cookieless {
                match Visit::read(*offset, team.id, captured, &properties, &team.rules) {
                    Ok(found) => visit = Some(found),
                    Err(reason) => skip = Some(reason),
                }
            }
            if skip.is_none() {
                let key = event_key(team.id, captured, captured.timestamp);
                // An SDK that got no answer sends the same `sent_at` again, and the
                // corrected time may then be on the next day.
                let is_repeat = other_day(captured.timestamp)
                    .is_some_and(|day| self.window.contains(&event_key(team.id, captured, day)));
                if !is_repeat && self.window.insert(key) {
                    fresh.push((team.id, key));
                } else {
                    skip = Some(Skip::Duplicate);
                }
            }
            match skip {
                Some(skip) => {
                    plan.skipped.insert(*offset, skip);
                }
                None => visits.extend(visit),
            }
        }
        let postgres = &self.context.postgres;
        let assign = async |_| cookieless::assign(postgres, &visits).await;
        (plan.cookieless, plan.visitors) = until_done("cookieless", retry, assign).await;
        (plan, fresh)
    }

    /// The window does not have the events of a batch that was planned before, except
    /// for those that were stored. Returns the others.
    fn remember(&mut self, events: &[Event], plan: &Plan) -> Fresh {
        let mut fresh = vec![];
        for Event { offset, captured } in events {
            if let Some(Some(team)) = plan.teams.get(&captured.token)
                && !plan.skipped.contains_key(offset)
                && !plan.parked.contains(offset)
                && !plan.waiting.contains(offset)
            {
                let key = event_key(team.id, captured, captured.timestamp);
                if self.window.insert(key) {
                    fresh.push((team.id, key));
                }
            }
        }
        fresh
    }

    /// The index of each of these group types, made if there is room and `may_add`.
    /// `None`: Postgres keeps failing for this project.
    async fn index_groups(
        &mut self,
        project: ProjectId,
        kinds: Vec<String>,
        may_add: bool,
        asked: &mut Asked,
        patience: Option<Duration>,
    ) -> Option<HashMap<String, Option<u8>>> {
        let persons = self.context.persons.clone();
        let mut found = HashMap::new();
        for kind in kinds {
            let known = |types: &HashMap<ProjectId, HashMap<String, u8>>| {
                types.get(&project)?.get(&kind).copied()
            };
            let mut index = known(&self.group_types);
            if index.is_none() && !may_add && asked.listed.insert(project) {
                let list = async || persons.group_types(project).await;
                let types = self.try_for("group types", project, patience, list).await;
                let Some(types) = types else {
                    asked.listed.remove(&project);
                    return None;
                };
                self.group_types.entry(project).or_default().extend(types);
                index = known(&self.group_types);
            }
            if index.is_none() && may_add {
                let name = (project, kind);
                if !asked.no_room.contains(&name) {
                    let ask = async || persons.group_index(project, &name.1).await;
                    index = self.try_for("group types", project, patience, ask).await?;
                    match index {
                        Some(index) => {
                            let types = self.group_types.entry(project).or_default();
                            types.insert(name.1.clone(), index);
                        }
                        None => {
                            asked.no_room.insert(name.clone());
                        }
                    }
                }
                found.insert(name.1, index);
                continue;
            }
            found.insert(kind, index);
        }
        Some(found)
    }

    /// Keeps a record that cannot be read. Durable before the commit, because after
    /// that the log forgets it.
    async fn keep(&self, record: Record) {
        let directory = crate::unreadable::directory(&self.context);
        let path = directory.join(format!("{}-{}", self.context.log.log_id(), record.offset));
        until_done("unreadable", self.options.retry, async |_| {
            let (path, payload) = (path.clone(), record.payload.clone());
            let write = move || files::write(&path, &[&payload]);
            let result = tokio::task::spawn_blocking(write).await;
            result.map_err(std::io::Error::other)?
        })
        .await;
    }

    /// Stores the rows, normally in one insert. Returns their number.
    async fn insert(
        &self,
        token: &str,
        plan: &mut Plan,
        ready: Ready,
        warnings: &mut Warnings,
        is_repeat: bool,
    ) -> u64 {
        let Ready {
            pending,
            mut persons,
            read,
        } = ready;
        let count = pending.len();
        let limit = self.options.insert_bytes;
        let nonce = plan.nonce;
        let part = |insert: usize| format!("{token}/{nonce:08x}/{insert}");
        let is_split = !plan.splits.is_empty();
        let mut rows = Rows::default();
        let mut insert = 0;
        let mut person_json = PersonJson::new(self.options.person_bytes);
        let watched = self.context.live.watched();
        let mut live_events = vec![];
        for (n, one) in pending.into_iter().enumerate() {
            let Pending {
                offset,
                team,
                captured,
                built,
            } = one;
            if n % EVENTS_PER_TURN == EVENTS_PER_TURN - 1 {
                tokio::task::yield_now().await;
            }
            // One token must always mean the same rows. So where an insert ends is kept
            // before it is sent, and later attempts follow that.
            while plan.splits.get(insert).is_some_and(|next| offset >= *next) {
                self.send(std::mem::take(&mut rows), &part(insert), is_repeat)
                    .await;
                insert += 1;
            }
            let is_last = !plan.is_closed && insert == plan.splits.len();
            if is_last && rows.count > 0 && rows.len() > limit {
                plan.splits.push(offset);
                let save = async |_| self.plan_file.save(token, plan).await;
                until_done("plan", self.options.retry, save).await;
                self.send(std::mem::take(&mut rows), &part(insert), is_repeat)
                    .await;
                insert += 1;
            }
            for notice in &built.notices {
                let sample = json!({
                    "uuid": captured.uuid, "event": built.event, "timestamp": built.timestamp,
                });
                warnings.add(Some(team), notice, captured.received_at, 1, sample);
            }
            let person = if built.has_person {
                persons.get_mut(&team).and_then(Iterator::next)
            } else if built.reads_person {
                let known = read.get(&team).and_then(|own| own.get(&built.distinct_id));
                Some(known.cloned().unwrap_or_else(|| PersonResult {
                    mode: PersonMode::Full,
                    ..nobody(team, &built.distinct_id)
                }))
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
                let sample = json!({
                    "uuid": captured.uuid, "event": built.event, "timestamp": built.timestamp,
                });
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
                version: live_version(captured.received_at),
                received_at: captured.received_at,
                properties: &built.properties,
                elements_chain: &built.elements_chain,
                person_id: person.person_id,
                person_created_at: person.created_at,
                person_properties: match mode {
                    PersonMode::Full => {
                        let set = Object::parse(&built.set).unwrap_or_default();
                        person_json.text(&person.properties, &set.to_properties())
                    }
                    PersonMode::Propertyless | PersonMode::ForceUpgrade => "{}",
                },
                person_mode: mode,
                groups: &built.groups,
                session_id: &built.session_id,
                historical_migration: captured.historical_migration,
            });
            if watched.contains(&team) {
                live_events.extend(self.context.live.hold(LiveEvent {
                    team_id: team,
                    uuid: captured.uuid,
                    event: built.event.into(),
                    distinct_id: built.distinct_id.into(),
                    timestamp: built.timestamp,
                    properties: built.properties.into(),
                }));
            }
        }
        if person_json.shortened > 0 {
            let events = person_json.shortened;
            COUNTERS.events_shortened.fetch_add(events as u64, Relaxed);
            tracing::warn!(
                events,
                "many events of large persons, so some show only the short properties"
            );
        }
        // A later attempt can have rows of another size, from another GeoIP database, or because it
        // shows more of the persons than a careful one, or than another version.
        let shows_less = self.is_careful || person_json.shortened > 0;
        if !plan.is_closed && (insert > 0 || rows.len() > limit / 2 || shows_less) {
            plan.is_closed = true;
            let save = async |_| self.plan_file.save(token, plan).await;
            until_done("plan", self.options.retry, save).await;
        }
        let is_split = is_split || insert > 0;
        let last = if is_split { part(insert) } else { token.into() };
        self.send(rows, &last, is_repeat).await;
        for event in live_events {
            self.context.live.send(event);
        }
        count as u64
    }

    async fn send(&self, rows: Rows, token: &str, is_repeat: bool) {
        if rows.count == 0 {
            return;
        }
        let data = rows.finish();
        COUNTERS.last_batch_bytes.store(data.len() as u64, Relaxed);
        // The same data until it works, whatever the error is: a part may be stored.
        until_done("clickhouse", self.options.retry, async |attempt| {
            let timeout = self.options.insert_timeout * (attempt + 1).min(10);
            let clickhouse = &self.context.clickhouse;
            let is_repeated = attempt > 0;
            let may_be_known = is_repeat || is_repeated;
            let data = data.clone();
            let insert = rows::insert(clickhouse, data, token, timeout, is_repeated, may_be_known);
            let stored = insert.await;
            stored.inspect(|has_sessions| COUNTERS.stored(*has_sessions))
        })
        .await;
    }
}

/// What a warning says about its event. Not who sent it.
fn sample(event: &CapturedEvent) -> serde_json::Value {
    if event.event == CapturedEvent::REFUSED {
        // Made by capture, which leaves out what was in the event.
        return serde_json::from_str(event.properties.get()).unwrap_or_default();
    }
    json!({
        "uuid": event.uuid, "event": rules::event_name(event), "timestamp": event.timestamp,
    })
}

fn event_key(team: TeamId, event: &CapturedEvent, timestamp: DateTime<Utc>) -> Key {
    let name = rules::event_name(event);
    let distinct_id = match event.distinct_id.as_str() {
        COOKIELESS => COOKIELESS.into(),
        other => other.replace('\0', "\u{fffd}"),
    };
    key(team, timestamp, name, &distinct_id, event.uuid)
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
    /// What large persons may still take in the rows of this batch.
    left: usize,
    /// The last person that was made shorter, and what is shown of it.
    short: Option<(Arc<Properties>, Arc<Properties>)>,
    /// Events that do not show all of their person.
    shortened: usize,
}

impl PersonJson {
    /// Persons up to this size are always shown, and so much of the others.
    const SMALL: usize = 8 << 10;
    /// Longer values are the first to go. Filters and names are shorter.
    const LONG: usize = 1 << 10;

    fn new(left: usize) -> Self {
        Self {
            left,
            ..Self::default()
        }
    }

    /// The person with what the event has set, which is always there. Once the large persons of
    /// the batch have taken their room, only short properties of them. The same batch comes out
    /// the same.
    fn text(&mut self, person: &Arc<Properties>, set: &Properties) -> &str {
        if self.left > 0 {
            self.whole(person, set);
            if self.text.len() > Self::SMALL {
                self.left = self.left.saturating_sub(self.text.len());
            }
        } else {
            let short = self.short(person);
            self.shortened += usize::from(!Arc::ptr_eq(&short, person));
            self.whole(&short, set);
        }
        &self.text
    }

    /// The person itself if it is small.
    fn short(&mut self, person: &Arc<Properties>) -> Arc<Properties> {
        if let Some((of, short)) = &self.short
            && Arc::ptr_eq(of, person)
        {
            return short.clone();
        }
        let sized = person.iter();
        let sized = sized.map(|(key, value)| (key.len() + value.to_string().len(), key, value));
        let mut sized: Vec<_> = sized.collect();
        let all: usize = sized.iter().map(|one| one.0).sum();
        // The smallest first, or addresses of pages would push out the e-mail.
        sized.sort_by_key(|one| one.0);
        let (mut kept, mut short) = (0, Properties::new());
        for (size, key, value) in sized {
            if size > Self::LONG || kept + size > Self::SMALL {
                break;
            }
            kept += size;
            short.insert(key.clone(), value.clone());
        }
        let short = if all <= Self::SMALL {
            person.clone()
        } else {
            Arc::new(short)
        };
        self.short = Some((person.clone(), short.clone()));
        short
    }

    fn whole(&mut self, person: &Arc<Properties>, set: &Properties) {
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_persons_are_shown_short_once_their_room_is_used() {
        let properties = |value: serde_json::Value| -> Properties {
            serde_json::from_value(value).unwrap_or_default()
        };
        let large = json!({"long": "x".repeat(20_000), "plan": "pro", "n": 1});
        let large = Arc::new(properties(large));
        let small = Arc::new(properties(json!({"text": "y".repeat(5_000)})));
        let set = |n: i32| properties(json!({"n": n}));
        let read = |text: &str| properties(serde_json::from_str(text).unwrap_or_default());
        let mut json = PersonJson::new(30_000);
        for n in 1..=2 {
            let whole = read(json.text(&large, &set(n)));
            assert_eq!((whole.len(), &whole["n"]), (3, &json!(n)));
        }
        for n in 1..=3 {
            let short = read(json.text(&large, &set(n)));
            assert_eq!(short, properties(json!({"plan": "pro", "n": n})));
            assert_eq!(read(json.text(&small, &Properties::new())), *small);
        }
        // What the event has set itself, however long it is.
        let own = properties(json!({"long": "z".repeat(20_000)}));
        assert_eq!(read(json.text(&large, &own))["long"], own["long"]);
        assert_eq!(json.shortened, 4);
        // The small ones stay, whatever their names are.
        let pages = (0..10).map(|n| (format!("$a{n}"), "p".repeat(900).into()));
        let mut pages = Properties::from_iter(pages);
        pages.insert("email".into(), "a@example.com".into());
        let shown = read(json.text(&Arc::new(pages), &Properties::new()));
        assert_eq!(shown["email"], "a@example.com");
        assert_eq!(shown.len(), 10, "one of the pages has no room");
        // Many short ones are too much as well.
        let many = (0..5_000).map(|n| (format!("key{n}"), n.into()));
        let many = Arc::new(Properties::from_iter(many));
        let length = json.text(&many, &Properties::new()).len();
        assert!((4_000..20_000).contains(&length), "{length}");
    }
}
