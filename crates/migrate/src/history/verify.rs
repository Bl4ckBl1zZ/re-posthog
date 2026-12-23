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
use super::{History, HistoryError, Notes, Result, Tally, ai};
use crate::progress::{Progress as _, Severity, Unit, UnitId};
use crate::report::Section;
use crate::source::paging::{EventCursor, EventPages};

pub const STEP: &str = "verify events";
const TEAMS: &str = "verify_events";
const PAGE: usize = 20_000;
const TIMEOUT: Duration = Duration::from_secs(600);

const MISSING: (Severity, &str) = (Severity::Blocker, "events of the source that are not here");
pub const LATE: (Severity, &str) = (
    Severity::Blocker,
    "events that have arrived at the source since the last copy. Run `migrate copy --events` again",
);
const NOT_TEXT: (Severity, &str) = (
    Severity::Info,
    "events with bytes that are not text. Their names or ids differ, so they were not compared",
);
const GONE: (Severity, &str) = (
    Severity::Warning,
    "copied events that the source no longer has",
);
const TWICE: &str = "events that are here twice, sent here directly and copied, since their name, \
                     distinct id or day differs";

/// By name of the event: number and checksum of its keys.
type Sums = BTreeMap<String, (u64, u64)>;

#[derive(Deserialize)]
struct Sum {
    name: String,
    keys: u64,
    checksum: u64,
}

/// The same text for both sides, so that both mean the same.
fn sums_of(table: &str) -> String {
    format!(
        "SELECT hex(event) AS name, count() AS keys, sum(key) AS checksum FROM \
         (SELECT event, cityHash64(cityHash64(distinct_id), cityHash64(uuid)) AS key \
         FROM {table} WHERE team_id = {{team:Int64}} AND toDate(timestamp) = {{day:Date}} \
         GROUP BY event, key) GROUP BY event"
    )
}

fn to_sums(rows: Vec<Sum>) -> Sums {
    let rows = rows.into_iter();
    rows.map(|row| (row.name, (row.keys, row.checksum)))
        .collect()
}

/// What a closer look at a day has found, by name of the event.
#[derive(Default, Clone, Copy)]
struct Look {
    left_out: i64,
    missing: i64,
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
    let pages = pages(table, columns(table, has_mirror, false), PAGE);
    let deletes = Deletes::load(history, pass.deletes_since()).await?;
    let filter = Filter {
        history,
        deletes: &deletes,
    };
    let sql = sums_of(&table.path());
    let mut section = Section::new("events", "Events");
    let mut notes = Notes::default();
    let mut totals = Vec::new();
    let mut differences = Vec::new();
    let texts = ai::Source::new(history).await?;
    let mut compared = Vec::new();
    for (team, here) in &history.teams.copied {
        let mut tally = Tally::default();
        let (mut there, mut look, mut names) = (0_u64, Look::default(), 0_usize);
        let days = pages.days(&history.source.clickhouse, *team).await?;
        for day in &days {
            let source = history.source.clickhouse.query(sql.clone());
            let source = source.param("team", team).param("day", day);
            let source = to_sums(source.all().await?);
            let target = history.clickhouse.statement(sums_of("events"));
            let target = target.param("team", here).param("day", day);
            let target = to_sums(target.timeout(TIMEOUT).rows().await?);
            names += source.len();
            there += source.values().map(|sum| sum.0).sum::<u64>();
            let differ: BTreeSet<&String> = source
                .iter()
                .filter(|(name, sum)| target.get(*name) != Some(sum))
                .map(|(name, _)| name)
                .collect();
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
                if found.missing > 0 {
                    let number = |sums: &Sums| sums.get(&name).map_or(0, |sum| sum.0);
                    differences.push(vec![
                        json!(team),
                        json!(day),
                        json!(text_of(&name)),
                        json!(number(&source)),
                        json!(found.left_out),
                        json!(number(&target)),
                        json!(found.missing),
                    ]);
                }
            }
        }
        totals.push(vec![
            json!(team),
            json!(days.len()),
            json!(names),
            json!(there),
            json!(look.left_out),
            json!(look.missing),
        ]);
        let ai = texts.compare((*team, *here), &mut tally).await?;
        if ai.events + ai.differ + ai.alone > 0 {
            compared.push(vec![
                json!(team),
                json!(ai.events),
                json!(ai.differ),
                json!(ai.alone),
            ]);
        }
        let mut findings = tally.findings("events", &format!("environment {team}"));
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
        let result = if look.missing + ai.differ > 0 {
            "differs"
        } else {
            "fits"
        };
        history.say(&format!("environment {team}: {there} events, {result}"));
    }
    for team in &history.teams.missing {
        history.team(*team, "events", 1, &mut notes);
    }
    history.save_notes("verify_notes", STEP, &notes).await?;
    let unit = Unit {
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
        #[serde(flatten)]
        event: SourceEvent,
    }
    let history = filter.history;
    let mut pages = pages.clone();
    let keys = "hex(event) AS name_hex, cityHash64(distinct_id) AS h1, cityHash64(uuid) AS h2";
    pages.columns = format!("{keys}, {}", pages.columns);
    let began = pass.started().map_or(0, |time| time.timestamp_micros());
    let mut found: BTreeMap<String, Look> = BTreeMap::new();
    let mut after = EventCursor::default();
    loop {
        let source = &history.source.clickhouse;
        let page = pages.page::<Keyed>(source, team.0, day, &after).await?;
        let mut here = target_keys(history, team.1, day, &after, page.next.as_ref()).await?;
        for event in &page.unreadable {
            let key = &event.key;
            here.remove(&(key.event.clone(), key.distinct_id_hash, key.uuid_hash));
            if names.contains(&key.event) {
                found.entry(key.event.clone()).or_default().left_out += 1;
                tally.add(NOT_TEXT, SourceEvent::from_hex(&event.columns).uuid);
            }
        }
        let rows = page.rows.into_iter();
        let (keys, events): (Vec<Key>, Vec<SourceEvent>) = rows
            .filter(|row| names.contains(&row.name_hex))
            .map(|row| ((row.name_hex, row.h1, row.h2), row.event))
            .unzip();
        let reasons = filter.reasons(team, day, &events).await?;
        for ((key, event), reason) in keys.into_iter().zip(events).zip(reasons) {
            if here.remove(&key).is_some() {
                continue;
            }
            let look = found.entry(key.0).or_default();
            match reason {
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
        for ((name, ..), (version, uuid)) in here {
            if version == 0 && names.contains(&name) {
                tally.add(GONE, uuid);
            }
        }
        match page.next {
            Some(next) => after = next,
            None => return Ok(found),
        }
    }
}

/// Keys here after `after` up to `until`, with version and uuid.
async fn target_keys(
    history: &History<'_>,
    team: TeamId,
    day: &str,
    after: &EventCursor,
    until: Option<&EventCursor>,
) -> Result<HashMap<Key, (u64, Uuid)>> {
    #[derive(Deserialize)]
    struct Row {
        name_hex: String,
        h1: u64,
        h2: u64,
        id: Uuid,
        newest: u64,
    }
    let key = "(event, cityHash64(distinct_id), cityHash64(uuid))";
    let end = if until.is_some() {
        format!("AND {key} <= (unhex({{e2:String}}), {{a2:UInt64}}, {{b2:UInt64}})")
    } else {
        String::new()
    };
    let sql = format!(
        "SELECT hex(event) AS name_hex, cityHash64(distinct_id) AS h1, cityHash64(uuid) AS h2, \
         any(uuid) AS id, max(version) AS newest FROM events \
         WHERE team_id = {{team:Int64}} AND toDate(timestamp) = {{day:Date}} \
         AND {key} > (unhex({{e1:String}}), {{a1:UInt64}}, {{b1:UInt64}}) {end} \
         GROUP BY name_hex, h1, h2"
    );
    let rows = history.clickhouse.statement(sql);
    let mut rows = rows
        .param("team", team)
        .param("day", day)
        .param("e1", &after.event)
        .param("a1", after.distinct_id_hash)
        .param("b1", after.uuid_hash)
        .timeout(TIMEOUT);
    if let Some(until) = until {
        rows = rows
            .param("e2", &until.event)
            .param("a2", until.distinct_id_hash)
            .param("b2", until.uuid_hash);
    }
    let rows: Vec<Row> = rows.rows().await?;
    let rows = rows.into_iter();
    Ok(rows
        .map(|row| ((row.name_hex, row.h1, row.h2), (row.newest, row.id)))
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
