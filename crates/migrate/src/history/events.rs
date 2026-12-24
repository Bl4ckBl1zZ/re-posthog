//! `migrate copy --events`: a day of one environment after the other, in the order of the
//! sort key. 3.4 and 7.4 of `docs/compat/migration`.
//!
//! Every run is a pass. The first one copies all days, and later ones those with events
//! that have arrived since the pass before began. An interrupted pass goes on where it
//! was. Copied events have version 0, so an event that came here directly stays.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

use app_core::ids::TeamId;
use app_core::persons::{PersonMode, person_uuid};
use app_ingest::import::{OldEvent, import};
use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::deletes::{Deletes, Facts};
use super::{
    History, HistoryError, Notes, Result, Tally, ai, copied_table, from_micros, overrides,
};
use crate::left_out;
use crate::progress::{Finding, Fingerprint, Progress as _, Severity, Unit, UnitId};
use crate::report::Section;
use crate::schema::ChTable;
use crate::source::SourceError;
use crate::source::paging::{EventCursor, EventPage, EventPages, Hexed, LateDay};

pub const STEP: &str = "copy events";
/// One unit per day: `<environment>/<day>`.
pub const DAYS: &str = "events";
/// Units of [`DAYS`] too, so that a cutover waits for them: the pass, and the comparison
/// after it.
const PASS: &str = "pass";
pub const VERIFIED: &str = "compared";
const PAGE: usize = 20_000;
/// Events are stamped a while before they can be read.
const OVERLAP: Duration = Duration::from_secs(600);
/// For uuids in one query.
const UUIDS: usize = 1000;

const GONE: (Severity, &str) = (Severity::Info, "left out: deleted at the source");
const FORWARDED: (Severity, &str) = (Severity::Info, "left out: we have sent them there");
pub const LOST_HERE: (Severity, &str) = (
    Severity::Blocker,
    "we have sent them there, but they are not here. They were not copied, since somebody may \
     have deleted them here. If they are only late here, the next run finds them",
);
/// Only while a migration is being finished, when all clients send here. With steady traffic
/// some are always on their way, and the end would never come.
const NEW: (Severity, &str) = (
    Severity::Info,
    "left out: came here after the end of the migration had begun, and we have sent them there",
);
const NOT_JSON: (Severity, &str) = (
    Severity::Info,
    "properties that are not valid JSON. They were copied as they are",
);
const NOT_TEXT: (Severity, &str) = (
    Severity::Warning,
    "events with bytes that are not text. They were copied with the character U+FFFD in their place",
);

/// The state of a pass.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Pass {
    pub number: u32,
    /// Clock of the source when it began, less the overlap. The next pass looks for what
    /// has arrived since.
    pub watermark: String,
    /// The watermark of the pass before.
    since: Option<String>,
    /// What the user did not want then.
    #[serde(default)]
    left_out: Vec<String>,
    /// Days where the last comparison has found something, as `<environment>/<day>`.
    #[serde(default)]
    again: BTreeSet<String>,
}

impl Pass {
    pub async fn read(history: &History<'_>) -> Result<Option<(Self, bool)>> {
        let unit = history.progress.unit(&UnitId::new(DAYS, PASS)).await?;
        let pass = unit.and_then(|unit| {
            let pass = serde_json::from_value(unit.cursor?).ok()?;
            Some((pass, unit.completed_at.is_some()))
        });
        Ok(pass)
    }

    async fn save(&self, history: &History<'_>, is_done: bool) -> Result<()> {
        let unit = Unit {
            cursor: Some(json!(self)),
            completed_at: is_done.then(Utc::now),
            ..Unit::default()
        };
        let id = UnitId::new(DAYS, PASS);
        history.progress.save(&id, &unit, STEP, &[]).await?;
        // Whatever is copied now has to be compared again.
        let id = UnitId::new(DAYS, VERIFIED);
        let open = Unit::default();
        history.progress.save(&id, &open, STEP, &[]).await?;
        Ok(())
    }

    pub fn started(&self) -> Option<DateTime<Utc>> {
        time(&self.watermark)
    }

    /// Requests to delete from this time on can concern events that we have copied before.
    /// Also those between the last pass and this one, which can be done by now.
    pub fn deletes_since(&self) -> Option<DateTime<Utc>> {
        time(self.since.as_deref().unwrap_or(&self.watermark))
    }
}

fn time(text: &str) -> Option<DateTime<Utc>> {
    let time = NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f");
    time.ok().map(|time| time.and_utc())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DayCursor {
    pass: u32,
    after: EventCursor,
    tally: Tally,
    /// Events of the day that the user does not want, by name.
    #[serde(default)]
    left_out: BTreeMap<String, i64>,
}

/// A row as [`columns`] selects it.
#[derive(Debug, Deserialize)]
pub struct SourceEvent {
    pub uuid: Uuid,
    pub event: String,
    pub properties: String,
    pub timestamp: i64,
    pub distinct_id: String,
    pub elements_chain: String,
    pub created_at: i64,
    pub person_id: Uuid,
    /// Milliseconds.
    pub person_created_at: i64,
    pub person_properties: String,
    pub person_mode: String,
    pub historical: u8,
    pub arrived: Option<i64>,
    pub deleted: u8,
    pub marker: String,
}

/// When an event arrived, for the watermark.
fn arrival(table: &ChTable) -> &'static str {
    if table.has("inserted_at") {
        "coalesce(inserted_at, _timestamp)"
    } else {
        "_timestamp"
    }
}

/// Everything that a version of PostHog may not have gets its default. `whole` is false
/// for a comparison, which needs no content.
pub fn columns(table: &ChTable, has_mirror: bool, whole: bool) -> String {
    let or = |column: &str, there: &str, otherwise: &str| {
        if table.has(column) { there } else { otherwise }.to_owned()
    };
    let content = |column: &str| {
        if whole && table.has(column) {
            column.to_owned()
        } else {
            format!("'' AS {column}")
        }
    };
    let nil = "toUUID('00000000-0000-0000-0000-000000000000')";
    let person_id = or("person_id", "person_id", nil);
    let marker = if has_mirror {
        "JSONExtractString(properties, '$mirrored_by')"
    } else {
        "''"
    };
    let created = "toUnixTimestamp64Milli(toDateTime64(person_created_at, 3))";
    [
        "uuid".to_owned(),
        "event".to_owned(),
        content("properties"),
        "toUnixTimestamp64Micro(toDateTime64(timestamp, 6, 'UTC')) AS timestamp".to_owned(),
        "distinct_id".to_owned(),
        content("elements_chain"),
        "toUnixTimestamp64Micro(toDateTime64(created_at, 6, 'UTC')) AS created_at".to_owned(),
        format!("{person_id} AS person_id"),
        format!(
            "{} AS person_created_at",
            or("person_created_at", created, "toInt64(0)")
        ),
        content("person_properties"),
        format!(
            "{} AS person_mode",
            or("person_mode", "toString(person_mode)", "'full'")
        ),
        format!(
            "{} AS historical",
            or(
                "historical_migration",
                "toUInt8(historical_migration)",
                "toUInt8(0)"
            )
        ),
        format!(
            "{} AS arrived",
            or(
                "inserted_at",
                "toUnixTimestamp64Micro(toDateTime64(inserted_at, 6, 'UTC'))",
                "toUnixTimestamp64Micro(toDateTime64(_timestamp, 6, 'UTC'))"
            )
        ),
        format!(
            "{} AS deleted",
            or("is_deleted", "toUInt8(is_deleted)", "toUInt8(0)")
        ),
        format!("{marker} AS marker"),
    ]
    .join(", ")
}

impl SourceEvent {
    /// To look something up.
    pub fn only_key(uuid: Uuid, timestamp: i64) -> Self {
        Self {
            uuid,
            timestamp,
            ..Self::from_hex(&Hexed::new())
        }
    }

    /// An event with bytes that are not UTF-8.
    pub fn from_hex(columns: &Hexed) -> Self {
        let text = |name: &str| {
            let hex = columns.get(name).cloned().flatten().unwrap_or_default();
            let bytes = hex.as_bytes().chunks(2).map(|pair| {
                let digit = |byte: &u8| char::from(*byte).to_digit(16).unwrap_or(0);
                #[allow(clippy::cast_possible_truncation)]
                let byte = pair.iter().fold(0, |sum, byte| sum << 4 | digit(byte)) as u8;
                byte
            });
            String::from_utf8_lossy(&bytes.collect::<Vec<u8>>()).into_owned()
        };
        let number = |name: &str| text(name).parse::<i64>().unwrap_or_default();
        Self {
            uuid: text("uuid").parse().unwrap_or_default(),
            event: text("event"),
            properties: text("properties"),
            timestamp: number("timestamp"),
            distinct_id: text("distinct_id"),
            elements_chain: text("elements_chain"),
            created_at: number("created_at"),
            person_id: text("person_id").parse().unwrap_or_default(),
            person_created_at: number("person_created_at"),
            person_properties: text("person_properties"),
            person_mode: text("person_mode"),
            historical: u8::from(number("historical") != 0),
            arrived: text("arrived").parse().ok(),
            deleted: u8::from(number("deleted") != 0),
            marker: text("marker"),
        }
    }

    pub fn facts(&self, team: i64) -> Facts<'_> {
        Facts {
            team,
            uuid: self.uuid,
            person_id: self.person_id,
            distinct_id: &self.distinct_id,
            timestamp: self.timestamp,
            // One that was on its way when the delete was asked for came before it. Here only
            // this time is known, so [`Deletes::apply`] goes by it too.
            arrived: self.arrived.map(|at| at.min(self.created_at)),
        }
    }

    fn into_old(self, team: TeamId, persons: &HashMap<String, Uuid>) -> OldEvent {
        let person_id = if self.person_id.is_nil() {
            let known = persons.get(&self.distinct_id).copied();
            known.unwrap_or_else(|| person_uuid(team, &self.distinct_id))
        } else {
            self.person_id
        };
        OldEvent {
            team_id: team,
            uuid: self.uuid,
            event: self.event,
            distinct_id: self.distinct_id,
            timestamp: from_micros(self.timestamp),
            created_at: from_micros(self.created_at),
            properties: self.properties,
            elements_chain: self.elements_chain,
            person_id,
            person_created_at: DateTime::from_timestamp_millis(self.person_created_at)
                .unwrap_or_default(),
            person_properties: if self.person_properties.is_empty() {
                "{}".into()
            } else {
                self.person_properties
            },
            person_mode: match self.person_mode.as_str() {
                "propertyless" => PersonMode::Propertyless,
                "force_upgrade" => PersonMode::ForceUpgrade,
                _ => PersonMode::Full,
            },
            historical_migration: self.historical != 0,
        }
    }
}

/// Decides for each event whether it is copied. `None`: it is.
pub struct Filter<'a> {
    pub history: &'a History<'a>,
    pub deletes: &'a Deletes,
}

type Reason = (Severity, &'static str);

impl Filter<'_> {
    pub async fn reasons(
        &self,
        team: (i64, TeamId),
        day: &str,
        events: &[SourceEvent],
    ) -> Result<Vec<Option<Reason>>> {
        let mirror = self.history.target.mirror.as_ref();
        let is_ours = |event: &SourceEvent| {
            mirror.is_some_and(|mirror| !mirror.marker.is_empty() && mirror.marker == event.marker)
        };
        let ours: Vec<Uuid> = events
            .iter()
            .filter(|event| is_ours(event))
            .map(|event| event.uuid)
            .collect();
        let live = live(self.history, team.1, day, &ours).await?;
        let since = self.history.finishing;
        let since = since.map(|time| time.timestamp_micros());
        let reasons = events.iter().map(|event| {
            if event.deleted != 0 {
                Some(GONE)
            } else if let Some(reason) = self.deletes.reason(&event.facts(team.0)) {
                Some(reason)
            } else if !is_ours(event) {
                None
            } else if live.contains(&event.uuid) {
                Some(FORWARDED)
            } else if since.is_some_and(|since| event.created_at > since) {
                // It is safe in our log, or no client would have an answer and no event be there.
                Some(NEW)
            } else {
                // It was here when the person was deleted, and can have arrived there later.
                let ours = Facts {
                    arrived: None,
                    ..event.facts(team.0)
                };
                Some(self.deletes.reason(&ours).unwrap_or(LOST_HERE))
            }
        });
        Ok(reasons.collect())
    }
}

/// Which of the events came here directly, on this day.
async fn live(
    history: &History<'_>,
    team: TeamId,
    day: &str,
    uuids: &[Uuid],
) -> Result<HashSet<Uuid>> {
    #[derive(Deserialize)]
    struct Row {
        uuid: Uuid,
    }
    let mut found = HashSet::new();
    for part in uuids.chunks(UUIDS) {
        let rows = history.clickhouse.statement(
            "SELECT DISTINCT uuid FROM events WHERE team_id = {team:Int64} \
             AND toDate(timestamp) = {day:Date} AND version > 0 AND uuid IN {uuids:Array(UUID)}",
        );
        let rows = rows
            .param("team", team)
            .param("day", day)
            .param_array("uuids", part.iter().map(Uuid::to_string));
        found.extend(rows.rows::<Row>().await?.into_iter().map(|row| row.uuid));
    }
    Ok(found)
}

pub fn pages(table: &ChTable, columns: String, size: usize, without: &[String]) -> EventPages {
    EventPages {
        table: table.path(),
        columns,
        size,
        without: without.to_vec(),
    }
}

/// How many events of a day at the source have a name that the user does not want, by name.
/// Without those that we have sent there: they are here.
pub async fn left_out(
    history: &History<'_>,
    (team, here): (i64, TeamId),
    day: &str,
) -> Result<BTreeMap<String, i64>> {
    #[derive(Deserialize)]
    struct Ours {
        count: u64,
    }
    #[derive(Deserialize)]
    struct Row {
        name: String,
        count: i64,
    }
    let names = &history.config.left_out_events;
    if names.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mirror = history.target.mirror.as_ref();
    let mut marker = mirror.map_or("", |mirror| mirror.marker.as_str());
    if !marker.is_empty() {
        // The marker is in the properties, which are much to read for nothing.
        let ours = history.clickhouse.statement(
            "SELECT count() AS count FROM events WHERE team_id = {team:Int64} \
             AND toDate(timestamp) = {day:Date} AND version > 0 AND event IN {names:Array(String)}",
        );
        let ours = ours.param("team", here).param("day", day);
        let ours: Vec<Ours> = ours.param_array("names", names).rows().await?;
        if ours.iter().all(|ours| ours.count == 0) {
            marker = "";
        }
    }
    let table = history.events()?;
    let theirs = if marker.is_empty() {
        ""
    } else {
        "AND JSONExtractString(properties, '$mirrored_by') != {marker:String}"
    };
    let sql = format!(
        "SELECT event AS name, toInt64(uniqExact(cityHash64(distinct_id), cityHash64(uuid))) AS count \
         FROM {} WHERE team_id = {{team:Int64}} AND toDate(timestamp) = {{day:Date}} \
         AND event IN {{names:Array(String)}} {theirs} GROUP BY event",
        table.path()
    );
    let query = history.source.clickhouse.query(sql);
    let mut query = query.param("team", team).param("day", day);
    query = query.param_array("names", names.iter().cloned());
    if !marker.is_empty() {
        query = query.param("marker", marker);
    }
    let rows: Vec<Row> = query.all().await?;
    Ok(rows.into_iter().map(|row| (row.name, row.count)).collect())
}

/// One finding for each name. `days` names what they were counted in.
pub fn left_out_findings(
    team: i64,
    left_out: &BTreeMap<String, i64>,
    days: &str,
) -> impl Iterator<Item = Finding> {
    let names = left_out.iter().filter(|(_, count)| **count > 0);
    names.map(move |(name, count)| Finding {
        severity: Severity::Info,
        entity: "events".into(),
        item: format!("environment {team}, {name}"),
        reason: left_out::REASON.into(),
        count: *count,
        ids: Some(Fingerprint::of([format!("{days} {name} {count}")])),
    })
}

/// The server does not write merges into the events while a migration is open. But a job
/// that began before that may still do it. It would change the persons of copied events,
/// and [`Deletes::apply`] would not find these events any more.
async fn wait_for_jobs(history: &History<'_>) -> Result<()> {
    /// As long as such a job may take for one statement.
    const SECONDS: u32 = 3 * 3600;
    for second in 0..SECONDS {
        if !app_persons::are_changing(&history.postgres).await? {
            return Ok(());
        }
        if second == 0 {
            history.say("waiting for a job of the server that is changing events");
        }
        history.source.gate.sleep(Duration::from_secs(1)).await?;
    }
    Err(HistoryError::Other(
        "a job of the server is still changing events. Run the same command again later".into(),
    ))
}

/// Events that have arrived at the source since then, and not from us. None are expected once
/// all clients send here.
pub async fn direct(history: &History<'_>, since: DateTime<Utc>) -> Result<u64> {
    #[derive(Deserialize)]
    struct Row {
        total: u64,
        count: u64,
    }
    let Some(mirror) = &history.target.mirror else {
        return Ok(0);
    };
    let table = history.events()?;
    let names = &history.config.left_out_events;
    let sql = format!(
        "SELECT count() AS total, countIf(NOT has({{names:Array(String)}}, event)) AS count FROM {} \
         WHERE {} > fromUnixTimestamp64Micro({{since:Int64}}, 'UTC') \
         AND JSONExtractString(properties, '$mirrored_by') != {{marker:String}}",
        table.path(),
        arrival(table)
    );
    let query = history.source.clickhouse.query(sql);
    let query = query.param("since", since.timestamp_micros());
    let query = query.param_array("names", names.iter().cloned());
    let row: Row = query.param("marker", &mirror.marker).one().await?;
    if row.total > row.count {
        history.say(&format!(
            "{} events that are left out on the user's order have come to the old instance \
             directly since the end began: a client still sends there. Change its address, or \
             its new events will not be here",
            row.total - row.count
        ));
    }
    Ok(row.count)
}

pub async fn copy(history: &History<'_>) -> Result<Section> {
    let table = history.events()?;
    let pages = pages(
        table,
        columns(table, history.target.mirror.is_some(), true),
        PAGE,
        &history.config.left_out_events,
    );
    app_core::migration::open(&history.postgres).await?;
    // The server does this too, but looks only every five minutes: a short migration can be
    // over by then.
    app_persons::sessions::forget(&history.clickhouse).await?;
    wait_for_jobs(history).await?;
    let names = &history.config.left_out_events;
    let (mut pass, is_new) = match Pass::read(history).await? {
        // Some days may be copied without these events, and some with them.
        Some((old, false)) if &old.left_out != names => {
            history.say("other events are left out than before, so all days are copied again");
            let next = Pass {
                number: old.number + 1,
                since: None,
                watermark: String::new(),
                again: again(history).await?,
                left_out: names.clone(),
            };
            (next, true)
        }
        Some((pass, false)) => {
            history.say("going on with the copy that was interrupted");
            (pass, false)
        }
        Some((old, true)) => {
            // An event that is wanted now can be on any day.
            let is_less = old.left_out.iter().any(|name| !names.contains(name));
            if is_less {
                history.say("fewer events are left out than before, so all days are copied again");
            }
            let next = Pass {
                number: old.number + 1,
                left_out: names.clone(),
                since: Some(old.watermark).filter(|_| !is_less),
                watermark: String::new(),
                again: again(history).await?,
            };
            (next, true)
        }
        None => {
            let first = Pass {
                number: 1,
                left_out: names.clone(),
                ..Pass::default()
            };
            (first, true)
        }
    };
    // From before all times that a wrong clock can give.
    let since = pass.since.as_deref().unwrap_or("1900-01-01 00:00:00");
    let clickhouse = &history.source.clickhouse;
    let late = pages.late_days(clickhouse, arrival(table), Some(since), OVERLAP);
    let late = late.await?;
    if is_new {
        pass.watermark = late.watermark;
        pass.save(history, false).await?;
    }
    let mut notes = Notes::default();
    let mut days: BTreeMap<i64, Vec<LateDay>> = BTreeMap::new();
    for day in late.days {
        days.entry(day.team).or_default().push(day);
    }
    let done = history.progress.units(DAYS).await?;
    let mut open = pass.again.clone();
    for (name, unit) in &done {
        // Our own events can have arrived here after those that we sent there, and a store
        // can answer again.
        let cursor = unit.cursor.clone();
        let cursor = cursor.and_then(|cursor| serde_json::from_value::<DayCursor>(cursor).ok());
        let is_open = cursor.is_some_and(|cursor| {
            let reasons = [LOST_HERE.1, ai::UNREAD.1, ai::ASIDE.1];
            reasons.iter().any(|why| cursor.tally.0.contains_key(*why))
        });
        if is_open {
            open.insert(name.clone());
        }
    }
    for name in &open {
        let Some((team, day)) = name.split_once('/') else {
            continue;
        };
        let days = days.entry(team.parse().unwrap_or_default()).or_default();
        if days.iter().all(|known| known.day != day) {
            days.push(LateDay {
                team: team.parse().unwrap_or_default(),
                day: day.to_owned(),
                events: 0,
            });
        }
    }
    overrides::copy(history).await?;
    let deletes = Deletes::load(history, None).await?;
    let filter = Filter {
        history,
        deletes: &deletes,
    };
    let texts = ai::Source::new(history).await?;
    let size = AtomicUsize::new(PAGE);
    for (team, days) in days {
        let count = days.iter().map(|day| day.events).sum::<u64>();
        let count = i64::try_from(count).unwrap_or(i64::MAX);
        let Some(here) = history.team(team, "events", count, &mut notes) else {
            continue;
        };
        for day in &days {
            let name = format!("{team}/{}", day.day);
            let old = done.get(&name).cloned();
            copy_day(
                &filter,
                &pages,
                &size,
                &texts,
                (team, here),
                &day.day,
                &pass,
                old,
            )
            .await?;
        }
        sqlx::query("UPDATE teams SET ingested_event = true WHERE id = $1 AND NOT ingested_event")
            .bind(here)
            .execute(&history.postgres)
            .await?;
    }
    // Again, for what has changed since: 1.9 and 3.5.
    let merged = overrides::copy(history).await?;
    let deletes = Deletes::load(history, pass.deletes_since()).await?;
    deletes.apply(history).await?;
    // It may have made them again meanwhile, from events that are gone now.
    app_persons::sessions::forget(&history.clickhouse).await?;
    history.save_notes("events_notes", STEP, &notes).await?;
    pass.save(history, true).await?;

    history.say("now run `migrate verify --events`");

    let mut section = Section::new("events", "Events");
    section.fact("pass", pass.number);
    section.fact("distinct ids that belong to another person now", merged);
    copied_table(
        &mut section,
        &history.progress.units(DAYS).await?,
        "Copied events",
    );
    Ok(section)
}

/// Days that have to be copied again, says the last comparison.
async fn again(history: &History<'_>) -> Result<BTreeSet<String>> {
    let unit = history.progress.unit(&UnitId::new(DAYS, VERIFIED)).await?;
    let days = unit.and_then(|unit| unit.cursor);
    Ok(days
        .and_then(|days| serde_json::from_value(days).ok())
        .unwrap_or_default())
}

#[allow(clippy::too_many_arguments)]
async fn copy_day(
    filter: &Filter<'_>,
    pages: &EventPages,
    size: &AtomicUsize,
    texts: &ai::Source<'_>,
    (team, here): (i64, TeamId),
    day: &str,
    pass: &Pass,
    old: Option<Unit>,
) -> Result<()> {
    let history = filter.history;
    let mut unit = old.unwrap_or_default();
    let cursor = unit.cursor.take();
    let cursor = cursor.and_then(|cursor| serde_json::from_value::<DayCursor>(cursor).ok());
    // Of an earlier pass: all of the day again.
    let mut cursor = match cursor {
        Some(cursor) if cursor.pass == pass.number => {
            if unit.completed_at.is_some() {
                return Ok(());
            }
            cursor
        }
        _ => {
            unit = Unit::default();
            let left_out = left_out(history, (team, here), day).await?;
            let count: i64 = left_out.values().sum();
            unit.read += count;
            unit.skipped += count;
            DayCursor {
                pass: pass.number,
                left_out,
                ..DayCursor::default()
            }
        }
    };
    let read = async |after: EventCursor| {
        let source = &history.source.clickhouse;
        let mut pages = pages.clone();
        pages.size = size.load(Relaxed);
        let page = pages.page::<SourceEvent>(source, team, day, &after).await;
        if let Ok(page) = &page {
            // Events so large that the page had to be read again with fewer. One is left
            // for the next page.
            let read = page.rows.len() + page.unreadable.len() + page.older_versions + 1;
            let next = if page.next.is_some() && read < pages.size {
                read
            } else {
                pages.size + pages.size / 32
            };
            size.store(next.clamp(100, PAGE), Relaxed);
        }
        page
    };
    let mut page = read(cursor.after.clone()).await?;
    loop {
        // The next page is read while this one is stored.
        let next = page.next.clone();
        let next = async {
            match next {
                Some(after) => read(after).await.map(Some),
                None => Ok(None),
            }
        };
        let stored = store_page(
            filter,
            texts,
            (team, here),
            day,
            pass,
            page,
            &mut unit,
            &mut cursor,
        );
        let (stored, next) = tokio::join!(stored, next);
        stored?;
        let Some(next) = next? else {
            let (written, skipped) = (unit.written, unit.skipped);
            history.say(&format!(
                "environment {team}, {day}: {written} events copied, {skipped} left out"
            ));
            return Ok(());
        };
        page = next;
    }
}

#[allow(clippy::too_many_arguments)]
async fn store_page(
    filter: &Filter<'_>,
    texts: &ai::Source<'_>,
    (team, here): (i64, TeamId),
    day: &str,
    pass: &Pass,
    page: EventPage<SourceEvent>,
    unit: &mut Unit,
    cursor: &mut DayCursor,
) -> Result<()> {
    let history = filter.history;
    let id = UnitId::new(DAYS, format!("{team}/{day}"));
    let mut events = page.rows;
    for event in &page.unreadable {
        let event = SourceEvent::from_hex(&event.columns);
        cursor.tally.add(NOT_TEXT, event.uuid);
        events.push(event);
    }
    unit.read += i64::try_from(events.len()).unwrap_or_default();
    let reasons = filter.reasons((team, here), day, &events).await?;
    let mut wanted = Vec::with_capacity(events.len());
    // AI events whose texts are elsewhere.
    let mut split = Vec::new();
    for (event, reason) in events.into_iter().zip(reasons) {
        if let Some(reason) = reason {
            unit.skipped += 1;
            cursor.tally.add(reason, event.uuid);
        } else {
            unit.written += 1;
            if texts.is_split(&event) {
                split.push(event);
            } else {
                wanted.push(event);
            }
        }
    }
    store(history, (team, here), wanted, pass, &mut cursor.tally).await?;
    let mut size = ai::AT_ONCE;
    while !split.is_empty() {
        let filled = texts.fill((team, here), day, &mut split, &mut size).await?;
        for (reason, uuid) in filled.lacks {
            cursor.tally.add(reason, uuid);
        }
        let rest = split.split_off(filled.done);
        for uuid in &filled.aside {
            history.say(&format!(
                "environment {team}, {day}: the AI event {uuid} is put aside: larger than \
                 MIGRATE_LARGEST_AI_EVENT_MB, or not given by the source within its limits"
            ));
            unit.written -= 1;
            unit.skipped += 1;
        }
        split.retain(|event| !filled.aside.contains(&event.uuid));
        store(history, (team, here), split, pass, &mut cursor.tally).await?;
        split = rest;
    }
    let is_last = page.next.is_none();
    cursor.after = page.next.unwrap_or_default();
    unit.cursor = Some(json!(cursor));
    unit.completed_at = is_last.then(Utc::now);
    let mut findings = cursor
        .tally
        .findings("events", &format!("environment {team}"));
    findings.extend(left_out_findings(team, &cursor.left_out, day));
    history.progress.save(&id, unit, STEP, &findings).await?;
    Ok(())
}

async fn store(
    history: &History<'_>,
    (team, here): (i64, TeamId),
    events: Vec<SourceEvent>,
    pass: &Pass,
    tally: &mut Tally,
) -> Result<()> {
    let persons = persons(history, team, &events).await?;
    let events = events.into_iter();
    let events: Vec<OldEvent> = events.map(|event| event.into_old(here, &persons)).collect();
    let run = format!("{}:{}", history.config.source_name, pass.number);
    for uuid in import(&history.clickhouse, &events, &run).await? {
        tally.add(NOT_JSON, uuid);
    }
    Ok(())
}

/// Persons of events from before the source noted them.
async fn persons(
    history: &History<'_>,
    team: i64,
    events: &[SourceEvent],
) -> Result<HashMap<String, Uuid>> {
    let ids = events.iter().filter(|event| event.person_id.is_nil());
    // Postgres cannot have an id with this character.
    let ids = ids.filter(|event| !event.distinct_id.contains('\0'));
    let ids: HashSet<&str> = ids.map(|event| event.distinct_id.as_str()).collect();
    let ids: Vec<String> = ids.into_iter().map(str::to_owned).collect();
    let mut found = HashMap::new();
    if !history
        .schema
        .has("posthog_persondistinctid", "distinct_id")
    {
        return Ok(found);
    }
    let sql = format!(
        "SELECT d.distinct_id::text, p.uuid FROM posthog_persondistinctid d \
         JOIN {} p ON p.id = d.person_id AND p.team_id = d.team_id \
         WHERE d.team_id = $1::bigint AND d.distinct_id = ANY($2)",
        crate::source::ident(&history.schema.person_table)
    );
    let source = history
        .schema
        .connection(history.source, "posthog_persondistinctid");
    for part in ids.chunks(5000) {
        let query = source.query(sql.clone()).bind(team).bind(part.to_vec());
        let rows: Result<Vec<(String, Uuid)>, SourceError> = query.all().await;
        found.extend(rows.map_err(HistoryError::from)?);
    }
    Ok(found)
}
