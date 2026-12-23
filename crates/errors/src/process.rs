//! What happens to `$exception` events before they are stored: their stacks are resolved
//! with source maps, and each gets its fingerprint and its issue.

use std::collections::{BTreeMap, HashMap, HashSet};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use sqlx::types::Json;
use uuid::Uuid;

use crate::api::issues::Severity;
use crate::fingerprint::{self, Fingerprint};
use crate::messages::{self, Change};
use crate::releases::{self, Release, Wanted};
use crate::rules::{self, Rule};
use crate::stack::{self, Exception, Frame, Images, Kind, RawFrame, Spot, Stack, clean, shortened};
use crate::symbols::{Maps, Symbols, choose};

pub const EVENT: &str = "$exception";
const MAX_NAME: usize = 255;
/// It is in every message about the issue. The whole text stays in the events.
const MAX_DESCRIPTION: usize = 255;
/// Frames in one statement.
const FRAMES: usize = 500;
/// Frames of an event whose names are made readable, which takes time.
const MAX_NAMES: usize = 1000;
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
}

pub struct Processor {
    context: Context,
    symbols: Symbols,
    frames: moka::sync::Cache<(TeamId, String), ()>,
    /// What rules gave to issues, so that it is not written with every event.
    tags: moka::sync::Cache<(Uuid, String), ()>,
}

/// An event that is worked on. The properties that nobody looks at stay as the client
/// wrote them.
struct Work {
    uuid: Uuid,
    timestamp: DateTime<Utc>,
    is_historical: bool,
    properties: BTreeMap<String, Box<RawValue>>,
    list: Vec<Exception>,
    images: Images,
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
        Self {
            symbols: Symbols::new(context.clone()),
            frames: moka::sync::Cache::builder()
                .max_capacity(KNOWN_FRAMES)
                .time_to_live(std::time::Duration::from_secs(12 * 60 * 60))
                .build(),
            tags: moka::sync::Cache::builder()
                .max_capacity(KNOWN_FRAMES)
                .time_to_live(std::time::Duration::from_secs(12 * 60 * 60))
                .build(),
            context,
        }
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
        let mut outcomes = vec![];
        let mut works = vec![];
        for (at, item) in items.iter().enumerate() {
            outcomes.push(Outcome::AsItWas);
            match Work::read(item) {
                Ok(work) => works.push((at, work)),
                Err(changed) => outcomes[at] = changed.map_or(Outcome::AsItWas, Outcome::Stored),
            }
        }
        if !works.is_empty() {
            let own = works.iter_mut().map(|(_, work)| work).collect();
            let results = self.work(team, own).await?;
            for ((at, _), outcome) in works.iter().zip(results) {
                outcomes[*at] = outcome;
            }
        }
        Ok(outcomes)
    }

    async fn work(
        &self,
        team: TeamId,
        mut works: Vec<&mut Work>,
    ) -> Result<Vec<Outcome>, ApiError> {
        let rules = rules::load(&self.context.postgres, team).await?;
        let scripts = works.iter().flat_map(|work| work.raw_frames());
        let scripts = scripts.filter_map(|raw| raw.script());
        let scripts: HashSet<_> = scripts.collect();
        let scripts: Vec<_> = scripts.into_iter().collect();
        let maps = self.symbols.load(team, &scripts).await?;
        let wanted: Vec<Wanted> = works.iter().map(|work| work.release(&maps)).collect();
        let found = releases::find(&self.context.postgres, team, &wanted).await?;
        for (work, release) in works.iter_mut().zip(found) {
            if let Some(release) = release {
                work.set_release(&release);
            }
        }
        for (n, work) in works.iter_mut().enumerate() {
            if n % 20 == 19 {
                tokio::task::yield_now().await;
            }
            work.resolve(&maps);
            work.group(&rules);
        }
        self.keep_frames(team, &works).await?;
        let dropped: Vec<bool> = works.iter().map(|work| work.is_dropped(&rules)).collect();
        let kept = works.iter().zip(&dropped).filter(|(_, dropped)| !**dropped);
        let kept: Vec<&Work> = kept.map(|(work, _)| &**work).collect();
        let issues = self.issues(team, &kept, &rules).await?;
        self.tag(team, &kept, &rules, &issues).await?;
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

impl Work {
    /// The error is the event as it is stored without an issue. `None`: as it was.
    fn read(item: &Item) -> Result<Self, Option<String>> {
        let properties = serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(&item.properties);
        let mut properties = properties.map_err(|_| None)?;
        let mut list = read(&properties, "$exception_list").unwrap_or_default();
        // Postgres refuses it.
        if item.properties.contains("\\u0000") {
            without_nul(&mut list);
        }
        let list = stack::parse(&list);
        let mut list = match list {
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
            images,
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

    fn resolve(&mut self, maps: &Maps) {
        let mut before = 0;
        for (n, exception) in self.list.iter_mut().enumerate() {
            let id = Uuid::new_v5(&self.uuid, &n.to_le_bytes());
            exception.id = Some(id.to_string());
            exception.name_class(maps);
            if let Some(Stack::Raw { frames }) = &exception.stack {
                let frames = frames.iter().map(|raw| RawFrame(raw, &self.images));
                let frames = resolve_all(frames, maps, before);
                before += frames.len();
                exception.stack = Some(Stack::Resolved { frames });
            }
        }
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
        let mut new = stack::summary(&self.list);
        new.insert("$exception_list".to_owned(), json!(self.list));
        let mut add = |key: &str, value: Value| new.insert(key.to_owned(), value);
        add("$exception_fingerprint", json!(fingerprint.value));
        add("$exception_fingerprint_record", fingerprint.record.clone());
        add("$exception_issue_id", json!(issue));
        if let Some(version) = fingerprint.version {
            add("$exception_fingerprint_version", json!(version));
        }
        for (key, value) in &new {
            self.properties.insert(key.clone(), raw(value));
        }
        serde_json::to_string(&self.properties).unwrap_or_default()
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

impl Exception {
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
    before: usize,
) -> Vec<Frame> {
    let mut all = vec![];
    // The last frame that is not part of another, and whether its symbols name its parts.
    let mut lead: Option<(RawFrame<'_>, bool)> = None;
    for raw in frames {
        match &lead {
            Some((lead, has_parts)) if raw.is_inside(lead) => {
                if !has_parts {
                    all.push(raw.plain());
                }
            }
            _ => {
                let frames = resolve(&raw, maps, before + all.len() > MAX_NAMES);
                lead = Some((raw, frames.len() > 1));
                all.extend(frames);
            }
        }
    }
    all
}

fn resolve_program(raw: &RawFrame<'_>, maps: &Maps, is_late: bool) -> Vec<Frame> {
    let (image, address) = match raw.spot() {
        Spot::AsSent => return vec![raw.plain()],
        Spot::Unknown(reason) => return vec![raw.unknown(reason, is_late)],
        Spot::At { image, address } => (image, address),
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

/// More than one if the compiler put functions into each other.
fn resolve(raw: &RawFrame<'_>, maps: &Maps, is_late: bool) -> Vec<Frame> {
    if let Kind::Program = raw.kind() {
        return resolve_program(raw, maps, is_late);
    }
    let Some(script) = raw.script() else {
        return vec![raw.plain()];
    };
    let map = choose(maps, &script);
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
