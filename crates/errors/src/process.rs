//! What happens to `$exception` events before they are stored: their stacks are resolved
//! with source maps, and each gets its fingerprint and its issue.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::json::weight;
use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use sqlx::types::Json;
use uuid::Uuid;

use crate::api::issues::Severity;
use crate::attempts;
use crate::fingerprint::{self, Fingerprint};
use crate::loader::Loader;
use crate::messages::{self, Change};
use crate::releases::{self, Release, Wanted};
use crate::rules::{self, Rule};
use crate::stack::{
    self, Exception, Frame, Images, Kind, RawFrame, ScriptRef, Spot, Stack, clean, shortened,
};
use crate::symbols::{Maps, Missing, Symbols, choose, missing};

pub const EVENT: &str = "$exception";
const MAX_NAME: usize = 255;
/// It is in every message about the issue. The whole text stays in the events.
const MAX_DESCRIPTION: usize = 255;
/// Frames in one statement.
const FRAMES: usize = 500;
/// Frames of an event whose names are made readable, which takes time.
const MAX_NAMES: usize = 1000;
/// Events are worked on in parts of this many bytes, as they take many times as much memory
/// meanwhile.
const PART: usize = 2 << 20;
/// The same for what they take as values, once. Usual ones have ten times their bytes.
const PART_WEIGHT: usize = 32 << 20;
/// Events with more are stored as they came. The largest list of frames has a tenth of it.
const MAX_WEIGHT: usize = 96 << 20;
/// Frames and exceptions of one call. Events with more are stored as they came.
const MAX_FRAMES: usize = 60_000;
/// For what maps say about the frames of one call, in bytes: a long name or some lines of code
/// can be in many of them.
const MAX_FOUND: usize = 48 << 20;
/// An event is never stored with more than `ROOM` bytes and `GROWTH` times what it had when it
/// came, nor with more than `MAX_STORED`. What would be too long loses what was found out.
const ROOM: usize = 64 << 10;
const GROWTH: usize = 20;
const MAX_STORED: usize = 8 << 20;
/// After this time the other frames of an event stay as they came. It takes some milliseconds.
/// All these are times of a processor, as a server with much to do is slow with every event.
const TIME: Duration = Duration::from_millis(500);
/// The same for all events of one call.
const ALL_TIME: Duration = Duration::from_secs(10);
/// After this time an event is stored as it came, whatever still works on it. What takes a
/// release 0.11 s takes 1 to 1.5 s without optimisation, so there it is more.
const MOST_TIME: Duration = Duration::from_millis(if cfg!(debug_assertions) { 3000 } else { 1500 });
/// The same by the clock, for one that waits for something.
const MOST_WAIT: Duration = Duration::from_secs(10);
/// How often to look at how long an event takes.
const LOOK: Duration = Duration::from_millis(250);
/// Threads that never came back from an event. With so many, all are stored as they came.
const MOST_STUCK: usize = 4;
/// Known frames, so that they are not written with every event.
const KNOWN_FRAMES: u64 = 50_000;
static NO_IMAGES: Images = Images::none();

/// An `$exception` event.
pub struct Item {
    pub uuid: Uuid,
    pub timestamp: DateTime<Utc>,
    /// Brought in later. Nobody gets a message about it.
    pub is_historical: bool,
    /// JSON.
    pub properties: String,
    pub patience: Patience,
}

/// What to do about source maps that are not loaded yet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Patience {
    /// Load them here, while everything else waits. For a batch that was stored in part
    /// already, whose exceptions must come out as they did.
    Here,
    /// Load them meanwhile. The outcome is [`Outcome::Waiting`].
    Later,
    /// Go on without them.
    Over,
}

pub struct Processor {
    context: Context,
    symbols: Arc<Symbols>,
    loader: Loader,
    frames: moka::sync::Cache<(TeamId, String), ()>,
    /// What rules gave to issues, so that it is not written with every event.
    tags: moka::sync::Cache<(Uuid, String), ()>,
    /// Threads that still work on an event that was given up.
    stuck: Arc<AtomicUsize>,
    /// Batches that this process has begun, with their number of tries: only another start of
    /// the server counts as one.
    begun: moka::sync::Cache<(TeamId, Uuid), i32>,
    /// Events that this process has marked and works on, or could not unmark.
    marked: moka::sync::Cache<(TeamId, Uuid), ()>,
}

/// Events that a thread works on, one after the other.
struct Queue {
    works: VecDeque<(usize, Work)>,
    left: Left,
    /// Another one took over from the thread with a lower number.
    thread: usize,
    /// The thread, and its time when it began with its event.
    begun: Option<(i32, Duration)>,
}

/// The time that a thread of this process has worked.
fn time_of(thread: i32) -> Option<Duration> {
    let text = std::fs::read_to_string(format!("/proc/self/task/{thread}/stat")).ok()?;
    // Its name comes first and can have spaces.
    let mut fields = text.rsplit_once(')')?.1.split_whitespace().skip(11);
    let mut ticks = || fields.next()?.parse::<u64>().ok();
    Some(Duration::from_millis((ticks()? + ticks()?) * 10))
}

/// The time that this thread has worked.
fn own_time() -> Duration {
    let time = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::new(
        time.tv_sec.try_into().unwrap_or(0),
        time.tv_nsec.try_into().unwrap_or(0),
    )
}

/// An event that is worked on. The properties that nobody looks at stay as the client
/// wrote them.
struct Work {
    uuid: Uuid,
    timestamp: DateTime<Utc>,
    is_historical: bool,
    properties: BTreeMap<String, Box<RawValue>>,
    list: Vec<Exception>,
    /// The list was too long.
    is_cut: bool,
    images: Images,
    /// Bytes that it may have when it is stored.
    most: usize,
    /// From the best to the oldest.
    fingerprints: Vec<Fingerprint>,
    /// What rules look at. Empty without rules.
    seen: Map<String, Value>,
    assignee: Option<i64>,
}

/// What becomes of an event.
pub enum Outcome {
    AsItWas,
    /// The new properties.
    Stored(String),
    /// A rule or the status of its issue says that it is not stored.
    Dropped,
    /// Its source maps are loaded now. Nothing has happened for it yet.
    Waiting,
}

struct Issue {
    id: Uuid,
    status: String,
    resolved_at: Option<DateTime<Utc>>,
}

fn raw(value: &Value) -> Box<RawValue> {
    let null = || RawValue::NULL.to_owned();
    RawValue::from_string(value.to_string()).unwrap_or_else(|_| null())
}

fn read(properties: &BTreeMap<String, Box<RawValue>>, key: &str) -> Option<Value> {
    serde_json::from_str(properties.get(key)?.get()).ok()
}

fn read_text(properties: &BTreeMap<String, Box<RawValue>>, key: &str) -> Option<String> {
    let text = read(properties, key)?.as_str()?.replace('\0', "\u{fffd}");
    (!text.is_empty()).then_some(text)
}

fn without_nul(value: &mut Value) {
    match value {
        Value::String(text) if text.contains('\0') => *text = text.replace('\0', "\u{fffd}"),
        Value::Array(items) => items.iter_mut().for_each(without_nul),
        Value::Object(fields) => fields.values_mut().for_each(without_nul),
        _ => {}
    }
}

impl Processor {
    pub fn new(context: Context) -> Self {
        let symbols = Arc::new(Symbols::new(context.clone()));
        Self {
            loader: Loader::new(symbols.clone()),
            symbols,
            frames: moka::sync::Cache::builder()
                .max_capacity(KNOWN_FRAMES)
                .time_to_live(std::time::Duration::from_secs(12 * 60 * 60))
                .build(),
            tags: moka::sync::Cache::builder()
                .max_capacity(KNOWN_FRAMES)
                .time_to_live(std::time::Duration::from_secs(12 * 60 * 60))
                .build(),
            stuck: Arc::default(),
            begun: moka::sync::Cache::new(KNOWN_FRAMES),
            marked: moka::sync::Cache::new(KNOWN_FRAMES),
            context,
        }
    }

    /// Whether source maps of the project are loaded right now, so that asking again about
    /// what waits has no use.
    pub fn is_loading(&self, team: TeamId) -> bool {
        self.loader.is_busy(team)
    }

    /// One outcome per item, in their order. Can be repeated.
    /// The type says that it is `Send`: the compiler cannot find that out inside of the
    /// ingestion.
    pub fn process<'a>(
        &'a self,
        team: TeamId,
        items: &'a [Item],
    ) -> BoxFuture<'a, Result<Vec<Outcome>, ApiError>> {
        Box::pin(self.process_all(team, items))
    }

    async fn process_all(&self, team: TeamId, items: &[Item]) -> Result<Vec<Outcome>, ApiError> {
        let postgres = &self.context.postgres;
        let Some(first) = items.first().map(|item| item.uuid) else {
            return Ok(vec![]);
        };
        // The batch is the same after a restart.
        let tries = match self.begun.get(&(team, first)) {
            Some(tries) => tries,
            None => attempts::begin(postgres, team, first).await?,
        };
        self.begun.insert((team, first), tries);
        let result = self.process_again(team, items, tries).await;
        attempts::end(postgres, team, first, true).await?;
        self.begun.invalidate(&(team, first));
        result
    }

    /// `tries`: with this one.
    async fn process_again(
        &self,
        team: TeamId,
        items: &[Item],
        tries: i32,
    ) -> Result<Vec<Outcome>, ApiError> {
        let postgres = &self.context.postgres;
        let mut given_up = HashSet::new();
        if tries > 1 {
            let all: Vec<Uuid> = items.iter().map(|item| item.uuid).collect();
            given_up = attempts::marked(postgres, team, &all).await?;
            given_up.retain(|event| !self.marked.contains_key(&(team, *event)));
        }
        let mut outcomes = Vec::with_capacity(items.len());
        let mut left = Left::default();
        if tries >= attempts::MANY {
            tracing::warn!(
                tries,
                "exceptions are worked on one by one, as one may end the server"
            );
            for item in items {
                let one = std::slice::from_ref(item);
                if !given_up.contains(&item.uuid) {
                    self.marked.insert((team, item.uuid), ());
                    attempts::mark(postgres, team, &[item.uuid]).await?;
                }
                let result = self.part(team, one, &mut left, &given_up).await;
                // It stays marked if it took too long.
                if self.marked.contains_key(&(team, item.uuid)) {
                    attempts::end(postgres, team, item.uuid, false).await?;
                    self.marked.invalidate(&(team, item.uuid));
                }
                outcomes.extend(result?);
            }
            return Ok(outcomes);
        }
        let mut rest = items;
        while !rest.is_empty() {
            let (mut bytes, mut sum) = (0, 0);
            let more = rest.iter().take_while(|item| {
                let is_first = bytes == 0;
                bytes += item.properties.len().max(1);
                sum += weight(&item.properties);
                is_first || bytes <= PART && sum <= PART_WEIGHT
            });
            let (part, after) = rest.split_at(more.count());
            rest = after;
            outcomes.extend(self.part(team, part, &mut left, &given_up).await?);
        }
        Ok(outcomes)
    }

    async fn part(
        &self,
        team: TeamId,
        items: &[Item],
        left: &mut Left,
        given_up: &HashSet<Uuid>,
    ) -> Result<Vec<Outcome>, ApiError> {
        let mut outcomes = vec![];
        let mut works = vec![];
        for (at, item) in items.iter().enumerate() {
            outcomes.push(Outcome::AsItWas);
            if given_up.contains(&item.uuid) {
                outcomes[at] =
                    item.as_it_came("the server ended while it worked on this exception");
                continue;
            }
            if weight(&item.properties) > MAX_WEIGHT {
                outcomes[at] = item.as_it_came("the exception has too many values");
                continue;
            }
            match Work::read(item, left) {
                Ok(work) => works.push((at, work)),
                Err(changed) => outcomes[at] = changed.map_or(Outcome::AsItWas, Outcome::Stored),
            }
        }
        if works.is_empty() {
            return Ok(outcomes);
        }
        let rules = Arc::new(rules::load(&self.context.postgres, team).await?);
        let scripts = works.iter().flat_map(|(_, work)| work.raw_frames());
        let scripts = scripts.filter_map(|raw| raw.script());
        let scripts: HashSet<_> = scripts.collect();
        let scripts: Vec<_> = scripts.into_iter().collect();
        let is_here = items.iter().any(|item| item.patience == Patience::Here);
        let (mut maps, open) = self.symbols.load(team, &scripts, is_here).await?;
        if !open.is_empty() {
            works.retain(|(at, work)| {
                let mut wanted = work.open_scripts(&open).peekable();
                if items[*at].patience != Patience::Later || wanted.peek().is_none() {
                    return true;
                }
                self.loader.load(team, wanted);
                outcomes[*at] = Outcome::Waiting;
                false
            });
            let late = || Err(missing("The source map did not arrive in time"));
            maps.extend(open.into_iter().map(|name| (name, late())));
        }
        let wanted: Vec<Wanted> = works.iter().map(|(_, work)| work.release(&maps)).collect();
        let found = releases::find(&self.context.postgres, team, &wanted).await?;
        for ((_, work), release) in works.iter_mut().zip(found) {
            if let Some(release) = release {
                work.set_release(&release);
            }
        }
        let (mut works, late) = self.resolve(works, Arc::new(maps), &rules, left).await;
        if !late.is_empty() {
            let events: Vec<Uuid> = late.iter().map(|&at| items[at].uuid).collect();
            attempts::mark(&self.context.postgres, team, &events).await?;
            for event in events {
                self.marked.invalidate(&(team, event));
            }
        }
        for at in late {
            outcomes[at] = items[at].as_it_came("the server could not work on it in time");
        }
        let own = works.iter_mut().map(|(_, work)| work).collect();
        let results = self.group(team, own, &rules).await?;
        for ((at, _), outcome) in works.iter().zip(results) {
            outcomes[*at] = outcome;
        }
        Ok(outcomes)
    }

    /// Resolves the stacks on another thread, so that no event can hold this one for long. Also
    /// gives back which ones took too long, or ended their thread.
    async fn resolve(
        &self,
        works: Vec<(usize, Work)>,
        maps: Arc<Maps>,
        rules: &Arc<Vec<Rule>>,
        left: &mut Left,
    ) -> (Vec<(usize, Work)>, Vec<usize>) {
        let mut wanted: VecDeque<usize> = works.iter().map(|(at, _)| *at).collect();
        let queue = Arc::new(Mutex::new(Queue {
            works: works.into(),
            left: std::mem::take(left),
            thread: 0,
            begun: None,
        }));
        let (mut done, mut late) = (vec![], vec![]);
        let mut thread = 0;
        while !wanted.is_empty() {
            if self.stuck.load(Ordering::Relaxed) >= MOST_STUCK {
                tracing::error!(
                    "too many exceptions took too long, others are stored as they came"
                );
                late.extend(wanted.drain(..));
                break;
            }
            let (sender, mut results) = tokio::sync::mpsc::unbounded_channel();
            let (own, maps, rules) = (queue.clone(), maps.clone(), rules.clone());
            let stuck = self.stuck.clone();
            // Not one of tokio's: the process can only end when all of those are done.
            let work = move || {
                while let Some((at, mut work, mut left)) = next(&own, thread) {
                    #[cfg(test)]
                    work.misbehave();
                    work.resolve(&maps, &mut left);
                    work.group(&rules);
                    let mut queue = lock(&own);
                    if queue.thread != thread {
                        stuck.fetch_sub(1, Ordering::Relaxed);
                        return;
                    }
                    queue.left = left;
                    if sender.send((at, work)).is_err() {
                        return;
                    }
                }
            };
            let begun = std::thread::Builder::new().name("exceptions".to_owned());
            if let Err(error) = begun.spawn(work) {
                tracing::error!(%error, "no thread for exceptions, so they are stored as they came");
                late.extend(wanted.drain(..));
                break;
            }
            let mut waited = Duration::ZERO;
            loop {
                match tokio::time::timeout(LOOK, results.recv()).await {
                    Ok(Some(one)) => {
                        waited = Duration::ZERO;
                        wanted.pop_front();
                        done.push(one);
                    }
                    // All are done, or it ended with one.
                    Ok(None) => break,
                    Err(_) => {
                        let mut queue = lock(&queue);
                        // It may have been done right now.
                        if !results.is_empty() {
                            continue;
                        }
                        waited += LOOK;
                        let worked = queue.begun.and_then(|(thread, start)| {
                            Some(time_of(thread)?.saturating_sub(start))
                        });
                        if waited < MOST_WAIT && worked.is_none_or(|time| time < MOST_TIME) {
                            continue;
                        }
                        queue.thread += 1;
                        self.stuck.fetch_add(1, Ordering::Relaxed);
                        break;
                    }
                }
            }
            thread = lock(&queue).thread;
            if let Some(at) = wanted.pop_front() {
                tracing::error!("an exception took too long or ended its thread");
                late.push(at);
            }
        }
        *left = std::mem::take(&mut lock(&queue).left);
        (done, late)
    }

    async fn group(
        &self,
        team: TeamId,
        mut works: Vec<&mut Work>,
        rules: &[Rule],
    ) -> Result<Vec<Outcome>, ApiError> {
        self.keep_frames(team, &works).await?;
        let dropped: Vec<bool> = works.iter().map(|work| work.is_dropped(rules)).collect();
        let kept = works.iter().zip(&dropped).filter(|(_, dropped)| !**dropped);
        let kept: Vec<&Work> = kept.map(|(work, _)| &**work).collect();
        let issues = self.issues(team, &kept, rules).await?;
        self.tag(team, &kept, rules, &issues).await?;
        let outcomes = works.iter_mut().zip(dropped).map(|(work, dropped)| {
            let known = work.fingerprints.iter();
            let found = known
                .filter_map(|fingerprint| Some((fingerprint, issues.get(&fingerprint.value)?)))
                .next();
            match found {
                Some((fingerprint, issue)) if !dropped && issue.status != "suppressed" => {
                    let (fingerprint, id) = (fingerprint.clone(), issue.id);
                    Outcome::Stored(work.write(&fingerprint, id))
                }
                _ => Outcome::Dropped,
            }
        });
        Ok(outcomes.collect())
    }

    /// Gives issues the tags of the rules that match, also when they have been there for long.
    /// What a person took away stays away.
    async fn tag(
        &self,
        team: TeamId,
        works: &[&Work],
        rules: &[Rule],
        issues: &HashMap<String, Issue>,
    ) -> Result<(), ApiError> {
        let mut new = HashSet::new();
        for rule in rules {
            let Some(tag) = rule.tag.as_ref().filter(|_| rule.kind == "tag") else {
                continue;
            };
            for work in works.iter().filter(|work| rule.matches(&work.seen)) {
                let mut own = work.fingerprints.iter();
                let issue = own.find_map(|fingerprint| issues.get(&fingerprint.value));
                new.extend(issue.map(|issue| (issue.id, tag.clone())));
            }
        }
        new.retain(|one| !self.tags.contains_key(one));
        if new.is_empty() {
            return Ok(());
        }
        let (ids, names): (Vec<Uuid>, Vec<&str>) =
            new.iter().map(|(id, name)| (*id, name.as_str())).unzip();
        sqlx::query(
            "INSERT INTO error_issue_tags (team_id, issue_id, name) \
             SELECT $1, i.id, t.name FROM unnest($2::uuid[], $3::text[]) AS t (id, name) \
             JOIN error_issues i ON i.id = t.id AND i.team_id = $1 \
             ORDER BY i.id, t.name ON CONFLICT DO NOTHING",
        )
        .bind(team)
        .bind(ids)
        .bind(names)
        .execute(&self.context.postgres)
        .await?;
        for one in new {
            self.tags.insert(one, ());
        }
        Ok(())
    }

    /// The issues of all fingerprints that have one. New ones are made, and resolved ones
    /// open again.
    async fn issues(
        &self,
        team: TeamId,
        works: &[&Work],
        rules: &[Rule],
    ) -> Result<HashMap<String, Issue>, ApiError> {
        let all = works.iter().flat_map(|work| &work.fingerprints);
        let all: HashSet<&str> = all.map(|fingerprint| fingerprint.value.as_str()).collect();
        let all: Vec<&str> = all.into_iter().collect();
        if all.is_empty() {
            return Ok(HashMap::new());
        }
        let mut issues = self.known_issues(team, &all).await?;
        for work in works {
            let mut own = work.fingerprints.iter();
            let known = own.find(|fingerprint| issues.contains_key(&fingerprint.value));
            let Some(known) = known else {
                let value = work.fingerprints[0].value.clone();
                let issue = self.make_issue(team, work, rules, &value).await?;
                issues.insert(value, issue);
                continue;
            };
            // What was captured before somebody resolved it says nothing new.
            let id = match &issues[&known.value] {
                issue
                    if issue.status == "resolved"
                        && issue.resolved_at.is_none_or(|at| work.timestamp > at) =>
                {
                    issue.id
                }
                _ => continue,
            };
            let mut transaction = self.context.postgres.begin().await?;
            let opened = sqlx::query(
                "UPDATE error_issues SET status = 'active', resolved_at = NULL \
                 WHERE id = $1 AND team_id = $2 AND status = 'resolved'",
            )
            .bind(id)
            .bind(team)
            .execute(&mut *transaction)
            .await?;
            if opened.rows_affected() == 1 && !work.is_historical {
                let change = Change::Reopened(Some(work.timestamp));
                messages::send(&self.context, &mut transaction, team, id, change).await?;
            }
            transaction.commit().await?;
            for issue in issues.values_mut().filter(|issue| issue.id == id) {
                "active".clone_into(&mut issue.status);
            }
        }
        Ok(issues)
    }

    async fn known_issues(
        &self,
        team: TeamId,
        fingerprints: &[&str],
    ) -> Result<HashMap<String, Issue>, ApiError> {
        let rows: Vec<(String, Uuid, String, Option<DateTime<Utc>>)> = sqlx::query_as(
            "SELECT f.fingerprint, i.id, i.status, i.resolved_at FROM error_fingerprints f \
             JOIN error_issues i ON i.id = f.issue_id \
             WHERE f.team_id = $1 AND f.fingerprint = ANY($2)",
        )
        .bind(team)
        .bind(fingerprints)
        .fetch_all(&self.context.postgres)
        .await?;
        let issues = rows
            .into_iter()
            .map(|(fingerprint, id, status, resolved_at)| {
                let issue = Issue {
                    id,
                    status,
                    resolved_at,
                };
                (fingerprint, issue)
            });
        Ok(issues.collect())
    }

    async fn make_issue(
        &self,
        team: TeamId,
        work: &Work,
        rules: &[Rule],
        fingerprint: &str,
    ) -> Result<Issue, ApiError> {
        let assign = |rule: &&Rule| rule.kind == "assignment" && rule.matches(&work.seen);
        let assignee = rules.iter().find(assign).and_then(|rule| rule.assignee);
        let first = &work.list[0];
        let given = |key: &str| read_text(&work.properties, key);
        let name = given("$issue_name").unwrap_or_else(|| first.kind.clone());
        let description = given("$issue_description").unwrap_or_else(|| first.value.clone());
        // The app knows best, then the rules.
        let mut severities = rules.iter().filter(|rule| rule.kind == "severity");
        let severity = given("$issue_severity")
            .and_then(|name| Severity::read(&name.to_ascii_lowercase()))
            .or_else(|| {
                let rule = severities.find(|rule| rule.matches(&work.seen))?;
                Severity::read(rule.severity.as_ref()?)
            })
            .or_else(|| severity(&given("$exception_level")?, first));
        let first_seen = work.timestamp.min(Utc::now());
        let id = Uuid::now_v7();
        let mut transaction = self.context.postgres.begin().await?;
        sqlx::query(
            "INSERT INTO error_issues (id, team_id, name, description, assignee_id, first_seen, severity) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(team)
        .bind(shortened(&clean(&name), MAX_NAME))
        .bind(shortened(&clean(&description), MAX_DESCRIPTION))
        .bind(assignee.or(work.assignee))
        .bind(first_seen)
        .bind(severity.map(Severity::name))
        .execute(&mut *transaction)
        .await?;
        let made = sqlx::query(
            "INSERT INTO error_fingerprints (team_id, fingerprint, issue_id, first_seen) \
             VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
        )
        .bind(team)
        .bind(fingerprint)
        .bind(id)
        .bind(first_seen)
        .execute(&mut *transaction)
        .await?;
        if made.rows_affected() == 0 {
            // Somebody else was faster.
            transaction.rollback().await?;
            let known = self.known_issues(team, &[fingerprint]).await?;
            let known = known.into_values().next();
            return known.ok_or_else(|| ApiError::Unavailable("The issue changes now.".into()));
        }
        if !work.is_historical {
            let change = Change::Created(work.timestamp);
            messages::send(&self.context, &mut transaction, team, id, change).await?;
        }
        transaction.commit().await?;
        Ok(Issue {
            id,
            status: "active".to_owned(),
            resolved_at: None,
        })
    }

    /// Keeps the code around new frames.
    async fn keep_frames(&self, team: TeamId, works: &[&mut Work]) -> Result<(), ApiError> {
        let mut new: BTreeMap<&str, &Frame> = BTreeMap::new();
        let mut keys = vec![];
        for frame in works
            .iter()
            .flat_map(|work| &work.list)
            .flat_map(Exception::frames)
        {
            // A frame that gets a map later is written again.
            let key = (team, format!("{}{}", frame.raw_id, frame.resolved));
            if frame.context.is_some() && !self.frames.contains_key(&key) {
                new.insert(&frame.raw_id, frame);
                keys.push(key);
            }
        }
        let new: Vec<&Frame> = new.into_values().collect();
        for part in new.chunks(FRAMES) {
            let ids: Vec<&str> = part.iter().map(|frame| frame.raw_id.as_str()).collect();
            let contexts: Vec<_> = part.iter().map(|frame| Json(&frame.context)).collect();
            let contents = part.iter().map(|frame| {
                let mut frame = json!(frame);
                if let Some(frame) = frame.as_object_mut() {
                    frame.remove("junk_drawer");
                    frame.remove("code_variables");
                }
                Json(frame)
            });
            sqlx::query(
                "INSERT INTO error_frames (team_id, raw_id, contents, context) \
                 SELECT $1, * FROM unnest($2::text[], $3::jsonb[], $4::jsonb[]) \
                 ON CONFLICT (team_id, raw_id) DO UPDATE SET contents = excluded.contents, \
                     context = excluded.context, seen_at = now()",
            )
            .bind(team)
            .bind(ids)
            .bind(contents.collect::<Vec<_>>())
            .bind(contexts)
            .execute(&self.context.postgres)
            .await?;
        }
        for key in keys {
            self.frames.insert(key, ());
        }
        Ok(())
    }
}

fn lock(queue: &Mutex<Queue>) -> std::sync::MutexGuard<'_, Queue> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// None if there is nothing to do any more for this thread.
fn next(queue: &Mutex<Queue>, thread: usize) -> Option<(usize, Work, Left)> {
    let mut queue = lock(queue);
    if queue.thread != thread {
        return None;
    }
    let (at, work) = queue.works.pop_front()?;
    let own = rustix::thread::gettid().as_raw_pid();
    queue.begun = time_of(own).map(|start| (own, start));
    let left = std::mem::take(&mut queue.left);
    // For the next thread, if this one does not give it back.
    queue.left = Left {
        frames: left.frames,
        found: left.found / 2,
        time: left.time.saturating_sub(MOST_TIME),
        ..Left::default()
    };
    Some((at, work, left))
}

impl Item {
    /// Without an issue. `reason` is for the web app.
    fn as_it_came(&self, reason: &str) -> Outcome {
        let properties = serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(&self.properties);
        let Ok(mut properties) = properties else {
            return Outcome::AsItWas;
        };
        properties.insert("$cymbal_errors".to_owned(), raw(&json!([reason])));
        serde_json::to_string(&properties).map_or(Outcome::AsItWas, Outcome::Stored)
    }
}

impl Work {
    /// What nobody has found yet.
    #[cfg(test)]
    fn misbehave(&self) {
        match self.list[0].value.as_str() {
            "takes too long" => {
                let start = own_time();
                while own_time() - start < MOST_TIME * 2 {}
            }
            "never ends" => loop {
                std::thread::park();
            },
            "ends its thread" => panic!("as wanted"),
            _ => {}
        }
    }

    /// The error is the event as it is stored without an issue. `None`: as it was.
    fn read(item: &Item, left: &mut Left) -> Result<Self, Option<String>> {
        let properties = serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(&item.properties);
        let mut properties = properties.map_err(|_| None)?;
        let mut list = read(&properties, "$exception_list").unwrap_or_default();
        // Postgres refuses it.
        if item.properties.contains("\\u0000") {
            without_nul(&mut list);
        }
        let list = stack::parse(&list).and_then(|(list, is_cut)| {
            let frames = list.iter().map(Exception::length).sum::<usize>() + list.len();
            let rest = left.frames.checked_sub(frames);
            left.frames = rest.ok_or("too many frames arrived at the same time")?;
            Ok((list, is_cut))
        });
        let (mut list, is_cut) = match list {
            Ok(list) => list,
            Err(reason) => {
                properties.insert("$cymbal_errors".to_owned(), raw(&json!([reason])));
                return Err(serde_json::to_string(&properties).ok());
            }
        };
        let lib = read_text(&properties, "$lib");
        let version = read_text(&properties, "$lib_version");
        stack::order(&mut list, lib.as_deref(), version.as_deref());
        let images = read(&properties, "$debug_images");
        let images = images.as_ref().map(Images::read).unwrap_or_default();
        Ok(Self {
            uuid: item.uuid,
            timestamp: item.timestamp,
            is_historical: item.is_historical,
            properties,
            list,
            is_cut,
            images,
            most: (ROOM + item.properties.len().saturating_mul(GROWTH)).min(MAX_STORED),
            fingerprints: vec![],
            seen: Map::new(),
            assignee: None,
        })
    }

    /// Before the stacks are resolved.
    fn raw_frames(&self) -> impl Iterator<Item = RawFrame<'_>> {
        let raw = self.list.iter().filter_map(|one| match &one.stack {
            Some(Stack::Raw { frames }) => Some(frames),
            _ => None,
        });
        raw.flatten().map(|raw| RawFrame(raw, &self.images))
    }

    /// Those of its scripts whose maps have these names.
    fn open_scripts(&self, open: &HashSet<String>) -> impl Iterator<Item = ScriptRef> {
        let scripts = self.raw_frames().filter_map(|raw| raw.script());
        scripts.filter_map(|script| {
            let is_open = |name: &Option<String>| name.as_ref().is_some_and(|n| open.contains(n));
            (is_open(&script.chunk_id) || is_open(&script.url)).then_some(ScriptRef {
                line: 1,
                column: 1,
                ..script
            })
        })
    }

    /// Before the stacks are resolved.
    fn release(&self, maps: &Maps) -> Wanted {
        let text = |key: &str| read_text(&self.properties, key);
        let id = text("$release_id").and_then(|id| id.parse().ok());
        let build = match read(&self.properties, "$app_build") {
            Some(Value::String(build)) => Some(build),
            Some(Value::Number(build)) => Some(build.to_string()),
            _ => None,
        };
        let hash = text("$app_namespace").and_then(|app| {
            let version = text("$app_version");
            releases::hash(&app, version.as_deref(), build.as_deref())
        });
        let scripts = self.raw_frames().filter_map(|raw| raw.script());
        let names = scripts.flat_map(|script| [script.chunk_id, script.url]);
        let used = names
            .flatten()
            .filter(|name| matches!(maps.get(name), Some(Ok(_))));
        let symbols: HashSet<String> = used.collect();
        Wanted {
            id,
            hash,
            symbols: symbols.into_iter().collect(),
        }
    }

    fn set_release(&mut self, release: &Release) {
        let (info, app) = release.properties();
        self.properties
            .insert("$exception_release".to_owned(), raw(&info));
        for (key, value) in app {
            let own = self.properties.entry(key.to_owned());
            own.or_insert_with(|| raw(&value));
        }
    }

    fn resolve(&mut self, maps: &Maps, left: &mut Left) {
        let start = own_time();
        left.names = MAX_NAMES;
        left.until = start + TIME.min(left.time);
        // The other half is for what every frame has.
        left.stored = self.most / 2;
        for (n, exception) in self.list.iter_mut().enumerate() {
            let id = Uuid::new_v5(&self.uuid, &n.to_le_bytes());
            exception.id = Some(id.to_string());
            exception.name_class(maps);
            if let Some(Stack::Raw { frames }) = &exception.stack {
                let frames = frames.iter().map(|raw| RawFrame(raw, &self.images));
                let frames = resolve_all(frames, maps, left);
                exception.stack = Some(Stack::Resolved { frames });
            }
        }
        left.time = left.time.saturating_sub(own_time().saturating_sub(start));
    }

    fn group(&mut self, rules: &[Rule]) {
        if !rules.is_empty() {
            let all = self.properties.iter();
            let all = all.filter_map(|(key, value)| {
                Some((key.clone(), serde_json::from_str(value.get()).ok()?))
            });
            self.seen = all.collect();
            self.seen.extend(stack::summary(&self.list));
        }
        if let Some(own) = read_text(&self.properties, "$exception_fingerprint") {
            self.fingerprints = vec![fingerprint::manual(&own)];
            return;
        }
        let grouping = rules.iter().filter(|rule| rule.kind == "grouping");
        if let Some(rule) = grouping.into_iter().find(|rule| rule.matches(&self.seen)) {
            self.fingerprints = vec![fingerprint::custom(rule.id)];
            self.assignee = rule.assignee;
            return;
        }
        let lib = read_text(&self.properties, "$lib");
        self.fingerprints = fingerprint::automatic(&self.list, lib.as_deref());
    }

    fn is_dropped(&self, rules: &[Rule]) -> bool {
        let mut rules = rules.iter().filter(|rule| rule.kind == "suppression");
        rules.any(|rule| rule.matches(&self.seen) && rule.takes(self.uuid))
    }

    fn write(&mut self, fingerprint: &Fingerprint, issue: Uuid) -> String {
        let lib = read_text(&self.properties, "$lib");
        let mut new = stack::summary(&self.list);
        new.insert("$exception_list".to_owned(), json!(self.list));
        let record = fingerprint.record(&self.list, lib.as_deref());
        new.insert("$exception_fingerprint_record".to_owned(), record);
        let mut problems = vec![];
        if self.is_cut {
            problems.push("$exception_list is too long, so a part of it is missing");
        }
        let text = self.text(new, fingerprint, issue, &problems);
        if text.len() <= self.most {
            return text;
        }
        drop(text);
        // As it came. It has its issue all the same.
        problems.push("the stack is too long with what is known about it, so it is as it came");
        self.text(Map::new(), fingerprint, issue, &problems)
    }

    /// The properties with `new` ones.
    fn text(
        &self,
        mut new: Map<String, Value>,
        fingerprint: &Fingerprint,
        issue: Uuid,
        problems: &[&str],
    ) -> String {
        let mut add = |key: &str, value: Value| new.insert(key.to_owned(), value);
        add("$exception_fingerprint", json!(fingerprint.value));
        if !problems.is_empty() {
            add("$cymbal_errors", json!(problems));
        }
        add("$exception_issue_id", json!(issue));
        if let Some(version) = fingerprint.version {
            add("$exception_fingerprint_version", json!(version));
        }
        let new: BTreeMap<String, Box<RawValue>> = new
            .into_iter()
            .map(|(key, value)| (key, raw(&value)))
            .collect();
        let mut all: BTreeMap<&str, &RawValue> = BTreeMap::new();
        for (key, value) in self.properties.iter().chain(&new) {
            all.insert(key, value);
        }
        serde_json::to_string(&all).unwrap_or_default()
    }
}

/// What the level of the event says, as in PostHog.
fn severity(level: &str, first: &Exception) -> Option<Severity> {
    match level.to_ascii_lowercase().as_str() {
        "fatal" | "critical" => Some(Severity::Critical),
        "warning" | "warn" => Some(Severity::Medium),
        "info" | "log" | "debug" | "trace" => Some(Severity::Low),
        "error" => match first.mechanism.as_ref()?.get("handled")?.as_bool()? {
            true => Some(Severity::Medium),
            false => Some(Severity::High),
        },
        _ => None,
    }
}

/// What one call may still use.
struct Left {
    frames: usize,
    /// For what maps say.
    found: usize,
    time: Duration,
    /// Of one event: when its time is over, by that of the thread.
    until: Duration,
    /// Of one event: names that are made readable.
    names: usize,
    /// Of one event: bytes of its frames.
    stored: usize,
    /// Frames whose code is known already. It is kept once.
    seen: HashSet<String>,
}

impl Default for Left {
    fn default() -> Self {
        Self {
            frames: MAX_FRAMES,
            found: MAX_FOUND,
            time: ALL_TIME,
            until: Duration::ZERO,
            names: MAX_NAMES,
            stored: MAX_STORED,
            seen: HashSet::new(),
        }
    }
}

impl Left {
    fn take(&mut self, frame: &mut Frame) {
        if frame.context.is_some() && !self.seen.insert(frame.raw_id.clone()) {
            frame.context = None;
        }
        self.names = self.names.saturating_sub(1);
        self.stored = self.stored.saturating_sub(frame.size());
        let all = frame.size() + frame.context_size();
        self.found = self.found.saturating_sub(all);
    }
}

impl Exception {
    fn length(&self) -> usize {
        match &self.stack {
            Some(Stack::Raw { frames }) => frames.len(),
            Some(Stack::Resolved { frames }) => frames.len(),
            None => 0,
        }
    }

    /// ProGuard gives the classes of exceptions short names too.
    fn name_class(&mut self, maps: &Maps) {
        let Some(Stack::Raw { frames }) = &self.stack else {
            return;
        };
        let id = frames
            .iter()
            .find_map(|raw| RawFrame(raw, &NO_IMAGES).map_id());
        let Some(Ok(map)) = id.and_then(|id| maps.get(id)) else {
            return;
        };
        let Some(module) = self.module.as_ref().and_then(Value::as_str) else {
            return;
        };
        let class = map.java_class(&format!("{module}.{}", self.kind));
        if let Some((module, kind)) = class.as_deref().and_then(|class| class.rsplit_once('.')) {
            self.module = Some(module.into());
            self.kind = shortened(kind, MAX_NAME);
        }
    }
}

fn resolve_all<'a>(
    frames: impl Iterator<Item = RawFrame<'a>>,
    maps: &Maps,
    left: &mut Left,
) -> Vec<Frame> {
    let mut all: Vec<Frame> = vec![];
    // The last frame that is not part of another, and whether its symbols name its parts.
    let mut lead: Option<(RawFrame<'_>, bool)> = None;
    for raw in frames {
        match &lead {
            Some((lead, has_parts)) if raw.is_inside(lead) => {
                if !has_parts {
                    let mut frame = raw.plain();
                    left.take(&mut frame);
                    all.push(frame);
                }
            }
            _ => {
                let has_time = own_time() < left.until;
                let maps = (left.found > 0 && left.stored > 0 && has_time).then_some(maps);
                let mut frames = resolve(&raw, maps, left.names == 0 || !has_time);
                frames.iter_mut().for_each(|frame| left.take(frame));
                lead = Some((raw, frames.len() > 1));
                all.extend(frames);
            }
        }
    }
    all
}

fn resolve_program(raw: &RawFrame<'_>, maps: Option<&Maps>, is_late: bool) -> Vec<Frame> {
    let (image, address) = match raw.spot() {
        Spot::AsSent => return vec![raw.plain()],
        Spot::Unknown(reason) => return vec![raw.unknown(reason, is_late)],
        Spot::At { image, address } => (image, address),
    };
    let Some(maps) = maps else {
        return vec![raw.unknown(TOO_MUCH, is_late)];
    };
    let places = match maps.get(image) {
        Some(Ok(map)) => map.find_in_program(address),
        Some(Err(missing)) => return vec![raw.unknown(&missing.reason, is_late)],
        None => {
            let reason = format!("No symbols were uploaded for {image}");
            return vec![raw.unknown(&reason, is_late)];
        }
    };
    match places.is_empty() {
        true => vec![raw.unknown("The symbols do not have this address", is_late)],
        false => raw.program_frames(places),
    }
}

const TOO_MUCH: &str =
    "Too many frames with long names or much code arrived at the same time, or they took too long";

/// More than one if the compiler put functions into each other. Without `maps` they have said
/// enough.
fn resolve(raw: &RawFrame<'_>, maps: Option<&Maps>, is_late: bool) -> Vec<Frame> {
    if let Kind::Program = raw.kind() {
        return resolve_program(raw, maps, is_late);
    }
    let Some(script) = raw.script() else {
        return vec![raw.plain()];
    };
    let too_much = Missing {
        reason: TOO_MUCH.to_owned(),
        may_be_plain: false,
    };
    let map = maps.map_or(Err(too_much), |maps| choose(maps, &script));
    let frame = match (raw.kind(), map) {
        (Kind::Java, Ok(map)) => {
            let (class, method, line, file) = raw.java();
            let places = map.find_in_java(class, method, line, file);
            if !places.is_empty() {
                return raw.java_frames(places);
            }
            raw.unnamed("The ProGuard mapping does not have this function")
        }
        (Kind::Hermes, Ok(_)) if raw.0.get("colno").is_none_or(Value::is_null) => raw.plain(),
        (Kind::Hermes, Ok(map)) => match map.find_in_hermes(script.column) {
            Some(place) => raw.hermes_frame(place),
            None => raw.unnamed("The source map does not have this place"),
        },
        (Kind::Java | Kind::Hermes, Err(missing)) => raw.unnamed(&missing.reason),
        (Kind::Other | Kind::Program, Ok(map)) => match map.find(script.line, script.column) {
            Some(place) => raw.resolved(place),
            None => raw.unresolved("The source map does not have this place", false),
        },
        (Kind::Other | Kind::Program, Err(missing)) => {
            raw.unresolved(&missing.reason, missing.may_be_plain)
        }
    };
    vec![frame]
}
