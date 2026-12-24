//! `migrate verify --events`: compares the events of both sides by environment, day and
//! name. 3.8 of `docs/compat/migration`.
//!
//! First by number and checksum of the distinct sort keys. Where these differ, each key
//! is looked at: it is here, or there is a reason why it was left out, or it is missing.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use app_core::ids::TeamId;
use chrono::Utc;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::deletes::Deletes;
use super::events::{self, Filter, Pass, SourceEvent, columns, pages};
use super::{History, HistoryError, Notes, Result, Tally, ai, overrides};
use crate::progress::{Progress as _, Severity, Unit, UnitId};
use crate::report::Section;
use crate::source::paging::{EventCursor, EventPages, Without};

pub const STEP: &str = "verify events";
const TEAMS: &str = "verify_events";
const PAGE: usize = 20_000;
const TIMEOUT: Duration = Duration::from_secs(600);

const MISSING: (Severity, &str) = (Severity::Blocker, "events of the source that are not here");
pub const LATE: (Severity, &str) = (
    Severity::Blocker,
    "events that have arrived at the source since the last copy. Run `migrate copy --events` again",
);
/// Only while a migration is being finished: `history::direct` counts them, and the finish says
/// how to bring them. With clients that still send there the end would never come.
const DIRECT: (Severity, &str) = (
    Severity::Info,
    "left out: clients have sent them to the source after the end of the migration had begun. \
     The next `migrate cutover --finish` brings them",
);
const NOT_TEXT: (Severity, &str) = (
    Severity::Info,
    "events with bytes that are not text. Their names or ids differ, so they were not compared",
);
const GONE: (Severity, &str) = (
    Severity::Blocker,
    "copied events that the source does not have: deleted there since, or here twice under \
     another name, id or day. `migrate copy --events` deletes those that it knows of",
);
const MOVED: (Severity, &str) = (
    Severity::Blocker,
    "events with another time here than at the source. The next `migrate copy --events` \
     copies them again",
);
const CHANGED: (Severity, &str) = (
    Severity::Blocker,
    "events whose properties or elements are not here as they are at the source. The next \
     `migrate copy --events` copies them again",
);
const OTHER_PERSON: (Severity, &str) = (
    Severity::Blocker,
    "events with another person, or other properties of their person, than at the source. The \
     next `migrate copy --events` copies them again",
);
const OTHER_MERGE: (Severity, &str) = (
    Severity::Blocker,
    "distinct ids whose events belong to another person here than after the merges at the \
     source. The next `migrate copy --events` brings them",
);
const TWICE: &str = "events that are here twice, sent here directly and copied, since their name, \
                     distinct id or day differs";

const BEFORE: &str = "were copied before MIGRATE_LEAVE_OUT_EVENTS had their name. They stay here, \
                      and were not compared";

/// By name of the event.
type Sums = BTreeMap<String, Sum>;

#[derive(Deserialize, Clone, PartialEq, Default)]
struct Sum {
    name: String,
    /// Number and checksum of the keys.
    keys: u64,
    checksum: u64,
    /// Of time, properties and elements.
    content: u64,
    person: u64,
    /// Events without a person, from an old version. They have got one here.
    nobody: u64,
    /// Here: those that were copied.
    copied: u64,
}

impl Sum {
    fn fits(&self, here: &Self) -> bool {
        self.keys == here.keys
            && self.checksum == here.checksum
            && self.content == here.content
            && (self.nobody > 0 || self.person == here.person)
    }
}

const NOBODY: &str = "toUUID('00000000-0000-0000-0000-000000000000')";

/// Checksums of one event as SQL: of its time, properties, elements and person. The same
/// for both sides.
struct Hashes {
    time: &'static str,
    properties: String,
    elements: &'static str,
    person: String,
    nobody: String,
}

impl Hashes {
    fn new(has: impl Fn(&str) -> bool) -> Self {
        let person_properties = if has("person_properties") {
            "if(person_properties = '', '{}', person_properties)"
        } else {
            "'{}'"
        };
        let id = if has("person_id") {
            "person_id"
        } else {
            NOBODY
        };
        Self {
            time: "toUnixTimestamp64Micro(toDateTime64(timestamp, 6, 'UTC'))",
            properties: format!(
                "if(startsWith(event, '$ai_'), {}, cityHash64(properties))",
                ai::hash_without_texts()
            ),
            elements: "cityHash64(elements_chain)",
            person: format!("cityHash64({id}, {person_properties})"),
            nobody: format!("toUInt64({id} = {NOBODY})"),
        }
    }
}

/// The same text for both sides, so that both mean the same. `newest` decides between
/// versions of an event. AI events are apart, since the texts were added to them here.
/// `without`: a condition for the events that are read.
fn sums_of(table: &str, hashes: &Hashes, newest: &str, copied: &str, without: &str) -> String {
    let part = |filter: &str, properties: &str| {
        format!(
            "SELECT event, cityHash64(cityHash64(distinct_id), cityHash64(uuid)) AS key, \
             argMax(({}, {}, {}, {copied}), {newest}) AS found FROM {table} \
             WHERE team_id = {{team:Int64}} AND toDate(timestamp) = {{day:Date}} AND {filter} {without} \
             GROUP BY event, key",
            format_args!(
                "cityHash64({}, {properties}, {})",
                hashes.time, hashes.elements
            ),
            hashes.person,
            hashes.nobody
        )
    };
    format!(
        "SELECT hex(event) AS name, count() AS keys, sum(key) AS checksum, \
         sum(found.1) AS content, sum(found.2) AS person, sum(found.3) AS nobody, \
         sum(found.4) AS copied FROM ({} UNION ALL {}) GROUP BY event",
        part("NOT startsWith(event, '$ai_')", "cityHash64(properties)"),
        part("startsWith(event, '$ai_')", &hashes.properties)
    )
}

fn to_sums(rows: Vec<Sum>) -> Sums {
    let rows = rows.into_iter();
    rows.map(|row| (row.name.clone(), row)).collect()
}

/// Days with events that were copied.
async fn days_here(history: &History<'_>, team: TeamId) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Day {
        day: String,
    }
    let rows = history.clickhouse.statement(
        "SELECT DISTINCT toString(toDate(timestamp)) AS day FROM events \
         WHERE team_id = {team:Int64} AND version = 0",
    );
    let rows: Vec<Day> = rows.param("team", team).timeout(TIMEOUT).rows().await?;
    Ok(rows.into_iter().map(|row| row.day).collect())
}

/// Copied events here with a name that the user does not want now.
async fn copied_before(history: &History<'_>, team: TeamId, names: &[String]) -> Result<i64> {
    #[derive(Deserialize)]
    struct Row {
        count: i64,
    }
    if names.is_empty() {
        return Ok(0);
    }
    let rows = history.clickhouse.statement(
        "SELECT toInt64(count()) AS count FROM events FINAL WHERE team_id = {team:Int64} \
         AND version = 0 AND event IN {names:Array(String)}",
    );
    let rows = rows.param("team", team).param_array("names", names);
    let rows: Vec<Row> = rows.timeout(TIMEOUT).rows().await?;
    Ok(rows.iter().map(|row| row.count).sum())
}

/// What a closer look at a day has found, by name of the event.
#[derive(Default, Clone, Copy)]
struct Look {
    left_out: i64,
    missing: i64,
    /// Here, but not the same, or here only.
    changed: i64,
}

pub async fn events(history: &History<'_>) -> Result<Section> {
    let table = history.events()?;
    let Some((pass, is_done)) = Pass::read(history).await? else {
        let text = "nothing was copied yet: run `migrate copy --events` first";
        return Err(HistoryError::Other(text.into()));
    };
    if !is_done {
        let text = "the copy is not finished: run `migrate copy --events` again";
        return Err(HistoryError::Other(text.into()));
    }
    let has_mirror = history.target.mirror.is_some();
    let names = &history.config.left_out_events;
    let without = events::without(history);
    let pages = pages(
        table,
        columns(table, has_mirror, false),
        PAGE,
        without.clone(),
    );
    let deletes = Deletes::load(history, pass.deletes_since()).await?;
    let filter = Filter {
        history,
        deletes: &deletes,
    };
    let there = Hashes::new(|column| table.has(column));
    let sql = sums_of(
        &table.path(),
        &there,
        "_timestamp",
        "toUInt64(1)",
        without.as_ref().map_or("", Without::sql),
    );
    let here_sql = sums_of(
        "events FINAL",
        &Hashes::new(|_| true),
        "version",
        "toUInt64(version = 0)",
        // Those that came here directly are compared like all others.
        match &without {
            Some(_) => "AND (event NOT IN {without:Array(String)} OR version > 0)",
            None => "",
        },
    );
    let mut again: BTreeSet<String> = BTreeSet::new();
    let mut section = Section::new("events", "Events");
    let mut notes = Notes::default();
    let mut totals = Vec::new();
    let mut differences = Vec::new();
    let texts = ai::Source::new(history).await?;
    let mut compared = Vec::new();
    for (team, here) in &history.teams.copied {
        let mut tally = Tally::default();
        let (mut there, mut look, mut parts) = (0_u64, Look::default(), 0_usize);
        let mut left_out = BTreeMap::new();
        let days = pages.days(&history.source.clickhouse, *team).await?;
        let days: BTreeSet<String> = days
            .into_iter()
            .chain(days_here(history, *here).await?)
            .collect();
        for day in &days {
            let source = history.source.clickhouse.query(sql.clone());
            let mut source = source.param("team", team).param("day", day);
            if let Some(without) = &without {
                source = without.bind(source);
                let more = events::left_out(history, (*team, *here), day).await?;
                crate::left_out::add(&mut left_out, &more);
            }
            let source = to_sums(source.all().await?);
            let target = history.clickhouse.statement(here_sql.clone());
            let mut target = target.param("team", here).param("day", day);
            if without.is_some() {
                target = target.param_array("without", names);
            }
            let target = target.setting("max_block_size", history.rows_at_once(*here, day).await?);
            let target = to_sums(target.timeout(TIMEOUT).rows().await?);
            parts += source.len();
            there += source.values().map(|sum| sum.keys).sum::<u64>();
            let differ = source
                .iter()
                .filter(|(name, sum)| target.get(*name).is_none_or(|here| !sum.fits(here)))
                .map(|(name, _)| name);
            let only_here = target
                .iter()
                .filter(|(name, sum)| sum.copied > 0 && !source.contains_key(*name))
                .map(|(name, _)| name);
            let differ: BTreeSet<&String> = differ.chain(only_here).collect();
            if differ.is_empty() {
                continue;
            }
            let found = look_at(
                &filter,
                &pages,
                (*team, *here),
                day,
                &differ,
                &pass,
                &mut tally,
            );
            for (name, found) in found.await? {
                look.left_out += found.left_out;
                look.missing += found.missing;
                look.changed += found.changed;
                if found.missing + found.changed > 0 {
                    again.insert(format!("{team}/{day}"));
                    let number = |sums: &Sums| sums.get(&name).map_or(0, |sum| sum.keys);
                    differences.push(vec![
                        json!(team),
                        json!(day),
                        json!(text_of(&name)),
                        json!(number(&source)),
                        json!(found.left_out),
                        json!(number(&target)),
                        json!(found.missing),
                        json!(found.changed),
                    ]);
                }
            }
        }
        let on_order: i64 = left_out.values().sum();
        there += u64::try_from(on_order).unwrap_or_default();
        look.left_out += on_order;
        totals.push(vec![
            json!(team),
            json!(days.len()),
            json!(parts),
            json!(there),
            json!(look.left_out),
            json!(look.missing),
            json!(look.changed),
        ]);
        let ai = texts.compare((*team, *here), &mut tally).await?;
        again.extend(ai.days.iter().map(|day| format!("{team}/{day}")));
        if ai.events + ai.differ + ai.alone > 0 {
            compared.push(vec![
                json!(team),
                json!(ai.events),
                json!(ai.differ),
                json!(ai.alone),
            ]);
        }
        let mut findings = tally.findings("events", &format!("environment {team}"));
        findings.extend(events::left_out_findings(*team, &left_out, "all days"));
        let before = copied_before(history, *here, names).await?;
        if before > 0 {
            findings.push(crate::progress::Finding {
                severity: Severity::Warning,
                entity: "events".into(),
                item: format!("environment {team}"),
                reason: BEFORE.into(),
                count: before,
                ids: None,
            });
        }
        let twice = twice(history, *here).await?;
        if twice > 0 {
            findings.push(crate::progress::Finding {
                severity: Severity::Warning,
                entity: "events".into(),
                item: format!("environment {team}"),
                reason: TWICE.into(),
                count: twice,
                ids: None,
            });
        }
        let unit = Unit {
            read: i64::try_from(there).unwrap_or(i64::MAX),
            completed_at: Some(Utc::now()),
            ..Unit::default()
        };
        let id = UnitId::new(TEAMS, team.to_string());
        history.progress.save(&id, &unit, STEP, &findings).await?;
        let result = if look.missing + look.changed + ai.differ > 0 {
            "differs"
        } else {
            "fits"
        };
        history.say(&format!("environment {team}: {there} events, {result}"));
    }
    for (team, ids) in overrides::compare(history).await? {
        notes.found.push(crate::progress::Finding {
            severity: OTHER_MERGE.0,
            entity: "events".into(),
            item: format!("environment {team}"),
            reason: OTHER_MERGE.1.into(),
            count: i64::try_from(ids.len()).unwrap_or(i64::MAX),
            ids: Some(crate::progress::Fingerprint::of(ids)),
        });
    }
    for team in &history.teams.missing {
        history.team(*team, "events", 1, &mut notes);
    }
    history.save_notes("verify_notes", STEP, &notes).await?;
    let unit = Unit {
        // The next copy does these days again.
        cursor: Some(json!(again)),
        completed_at: Some(Utc::now()),
        ..Unit::default()
    };
    let id = UnitId::new(events::DAYS, events::VERIFIED);
    history.progress.save(&id, &unit, STEP, &[]).await?;
    let columns = [
        "environment",
        "days",
        "days and names",
        "events at the source",
        "left out on purpose",
        "missing here",
        "other than at the source",
    ];
    section.whole_table("Compared", &columns, totals);
    let columns = [
        "environment",
        "day",
        "event",
        "at the source",
        "left out on purpose",
        "here",
        "missing here",
        "other than at the source",
    ];
    section.table("Differences", &columns, differences);
    let columns = [
        "environment",
        "events with texts",
        "differ",
        "without an event",
    ];
    section.table("Prompts and answers of AI events", &columns, compared);
    Ok(section)
}

fn text_of(hex: &str) -> String {
    let bytes = (0..hex.len() / 2).filter_map(|at| hex.get(at * 2..at * 2 + 2));
    let bytes = bytes.filter_map(|pair| u8::from_str_radix(pair, 16).ok());
    String::from_utf8_lossy(&bytes.collect::<Vec<u8>>()).into_owned()
}

/// A row by its key. The name is hex.
type Key = (String, u64, u64);

/// Looks at each event of the names that differ.
async fn look_at(
    filter: &Filter<'_>,
    pages: &EventPages,
    team: (i64, TeamId),
    day: &str,
    names: &BTreeSet<&String>,
    pass: &Pass,
    tally: &mut Tally,
) -> Result<BTreeMap<String, Look>> {
    #[derive(Deserialize)]
    struct Keyed {
        name_hex: String,
        h1: u64,
        h2: u64,
        content: u64,
        person: u64,
        nobody: u64,
        #[serde(flatten)]
        event: SourceEvent,
    }
    let history = filter.history;
    let mut pages = pages.clone();
    let table = history.events()?;
    let hashes = Hashes::new(|column| table.has(column));
    pages.columns = format!(
        "hex(event) AS name_hex, cityHash64(distinct_id) AS h1, cityHash64(uuid) AS h2, \
         cityHash64({}, {}) AS content, {} AS person, {} AS nobody, {}",
        hashes.properties, hashes.elements, hashes.person, hashes.nobody, pages.columns
    );
    let began = pass.started().map_or(0, |time| time.timestamp_micros());
    let at_once = history.rows_at_once(team.1, day).await?;
    let mut found: BTreeMap<String, Look> = BTreeMap::new();
    let mut after = EventCursor::default();
    // AI events that may only be written in another way.
    let mut unsure: BTreeMap<Uuid, String> = BTreeMap::new();
    loop {
        let source = &history.source.clickhouse;
        let page = pages.page::<Keyed>(source, team.0, day, &after).await?;
        let mut here =
            target_keys(history, team.1, day, at_once, &after, page.next.as_ref()).await?;
        for event in &page.unreadable {
            let key = &event.key;
            here.remove(&(key.event.clone(), key.distinct_id_hash, key.uuid_hash));
            if names.contains(&key.event) {
                found.entry(key.event.clone()).or_default().left_out += 1;
                tally.add(NOT_TEXT, SourceEvent::from_hex(&event.columns).uuid);
            }
        }
        let rows = page.rows.into_iter();
        let (keys, events): (Vec<_>, Vec<SourceEvent>) = rows
            .filter(|row| names.contains(&row.name_hex))
            .map(|row| {
                let person = (row.nobody == 0).then_some(row.person);
                let key: Key = (row.name_hex, row.h1, row.h2);
                ((key, row.content, person), row.event)
            })
            .unzip();
        let reasons = filter.reasons(team, day, &events).await?;
        let finishing = history
            .finishing
            .filter(|_| history.target.mirror.is_some());
        let finishing = finishing.map(|since| since.timestamp_micros());
        for (((key, content, person), event), reason) in keys.into_iter().zip(events).zip(reasons) {
            if let Some(ours) = here.remove(&key) {
                if ours.newest > 0 {
                    // It came here directly, and counts more than the copy.
                    continue;
                }
                let reason = if ours.time != event.timestamp {
                    MOVED
                } else if ours.content != content && ai::is_ai(&event.event) {
                    unsure.insert(event.uuid, key.0);
                    continue;
                } else if ours.content != content {
                    CHANGED
                } else if person.is_some_and(|person| person != ours.person) {
                    OTHER_PERSON
                } else {
                    continue;
                };
                found.entry(key.0).or_default().changed += 1;
                tally.add(reason, event.uuid);
                continue;
            }
            let look = found.entry(key.0).or_default();
            let is_direct = event
                .arrived
                .zip(finishing)
                .is_some_and(|(at, since)| at > since);
            match reason.or_else(|| is_direct.then_some(DIRECT)) {
                Some(reason) if reason.0 < Severity::Blocker => {
                    look.left_out += 1;
                    tally.add(reason, event.uuid);
                }
                other => {
                    look.missing += 1;
                    let is_late = event.arrived.is_some_and(|arrived| arrived >= began);
                    let reason = if is_late { LATE } else { MISSING };
                    tally.add(other.unwrap_or(reason), event.uuid);
                }
            }
        }
        for ((name, ..), ours) in here {
            // Copied before the user did not want them: `BEFORE`.
            let is_left_out = history.config.left_out_events.contains(&text_of(&name));
            if ours.newest == 0 && names.contains(&name) && !is_left_out {
                found.entry(name).or_default().changed += 1;
                tally.add(GONE, ours.id);
            }
        }
        match page.next {
            Some(next) => after = next,
            None => break,
        }
    }
    let ids: Vec<Uuid> = unsure.keys().copied().collect();
    for id in ai::changed(history, team, day, &ids).await? {
        if let Some(name) = unsure.remove(&id) {
            found.entry(name).or_default().changed += 1;
            tally.add(CHANGED, id);
        }
    }
    Ok(found)
}

/// An event here.
#[derive(Deserialize)]
struct Ours {
    name_hex: String,
    h1: u64,
    h2: u64,
    id: Uuid,
    newest: u64,
    time: i64,
    content: u64,
    person: u64,
}

/// Events here after `after` up to `until`.
async fn target_keys(
    history: &History<'_>,
    team: TeamId,
    day: &str,
    at_once: u64,
    after: &EventCursor,
    until: Option<&EventCursor>,
) -> Result<HashMap<Key, Ours>> {
    let hashes = Hashes::new(|_| true);
    let key = "(event, cityHash64(distinct_id), cityHash64(uuid))";
    let end = if until.is_some() {
        format!("AND {key} <= (unhex({{e2:String}}), {{a2:UInt64}}, {{b2:UInt64}})")
    } else {
        String::new()
    };
    let sql = format!(
        "SELECT hex(event) AS name_hex, cityHash64(distinct_id) AS h1, cityHash64(uuid) AS h2, \
         uuid AS id, version AS newest, {} AS time, cityHash64({}, {}) AS content, \
         {} AS person FROM events FINAL WHERE team_id = {{team:Int64}} AND toDate(timestamp) = {{day:Date}} \
         AND {key} > (unhex({{e1:String}}), {{a1:UInt64}}, {{b1:UInt64}}) {end}",
        hashes.time, hashes.properties, hashes.elements, hashes.person
    );
    let rows = history.clickhouse.statement(sql);
    let mut rows = rows
        .param("team", team)
        .param("day", day)
        .param("e1", &after.event)
        .param("a1", after.distinct_id_hash)
        .param("b1", after.uuid_hash)
        .setting("max_block_size", at_once)
        .timeout(TIMEOUT);
    if let Some(until) = until {
        rows = rows
            .param("e2", &until.event)
            .param("a2", until.distinct_id_hash)
            .param("b2", until.uuid_hash);
    }
    let rows: Vec<Ours> = rows.rows().await?;
    let rows = rows.into_iter();
    Ok(rows
        .map(|row| ((row.name_hex.clone(), row.h1, row.h2), row))
        .collect())
}

/// Events that are here live and as a copy with another key. 7.4.
async fn twice(history: &History<'_>, team: TeamId) -> Result<i64> {
    #[derive(Deserialize)]
    struct Row {
        count: i64,
    }
    let rows = history.clickhouse.statement(
        "SELECT toInt64(count()) AS count FROM events FINAL WHERE team_id = {team:Int64} \
         AND version = 0 AND uuid IN \
         (SELECT uuid FROM events WHERE team_id = {team:Int64} AND version > 0)",
    );
    let rows: Vec<Row> = rows.param("team", team).timeout(TIMEOUT).rows().await?;
    Ok(rows.first().map_or(0, |row| row.count))
}
