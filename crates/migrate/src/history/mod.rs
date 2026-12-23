//! `migrate copy` and `migrate verify` with `--events`, `--recordings` or `--logs`.
//!
//! - [`events`]: events by environment and day. [`verify`]: compares both sides.
//! - [`deletes`]: what must not be copied, because somebody asked to erase it.
//! - [`overrides`]: persons that were merged after their events were stored.
//! - [`logs`]: logs and spans.
//! - [`recordings`]: recordings out of the object stores of the source.
//!
//! All of it can be stopped anywhere and repeated: a page is stored at the target
//! before its position is saved, and storing it again changes nothing. The source is
//! only read, within the limits of [`crate::source`].

mod ai;
mod deletes;
mod events;
mod logs;
mod offline;
mod only_here;
mod overrides;
mod recordings;
mod verify;

use std::collections::{BTreeMap, BTreeSet};

use app_core::clickhouse::ClickHouse;
use app_core::ids::TeamId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

pub(crate) use recordings::LARGEST_READ;

use crate::cli::Say;
use crate::config::Config;
use crate::progress::{
    Finding, Fingerprint, Progress as _, ProgressError, Severity, TargetProgress, Unit, UnitId,
};
use crate::report::{Report, Section};
use crate::schema::{ChTable, SourceSchema};
use crate::source::{Source, SourceError};

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error(transparent)]
    Progress(#[from] ProgressError),
    /// Never with what the server says: that can hold data.
    #[error("the target ClickHouse {0}")]
    ClickHouse(String),
    #[error("{0}")]
    Other(String),
}

impl From<sqlx::Error> for HistoryError {
    fn from(error: sqlx::Error) -> Self {
        Self::Progress(error.into())
    }
}

impl From<app_core::clickhouse::Error> for HistoryError {
    fn from(error: app_core::clickhouse::Error) -> Self {
        use app_core::clickhouse::Error;
        Self::ClickHouse(match error {
            Error::Unreachable(_) => "is not reachable".into(),
            Error::Rejected { code, .. } => format!("answers error {code}"),
            Error::TooLarge => "got a request that is too large".into(),
            Error::NotDeleted => "does not delete rows".into(),
            Error::Result(_) => "gives an unexpected answer".into(),
        })
    }
}

type Result<T, E = HistoryError> = std::result::Result<T, E>;

/// Environments of the source.
#[derive(Debug, Default)]
struct Teams {
    /// By their id at the source: the id here.
    copied: BTreeMap<i64, TeamId>,
    /// Are being deleted at the source.
    leaving: BTreeSet<i64>,
    /// Exist at the source, but not here.
    missing: BTreeSet<i64>,
}

struct History<'a> {
    config: &'a Config,
    target: &'a app_core::config::Config,
    source: &'a Source,
    schema: SourceSchema,
    progress: &'a TargetProgress,
    postgres: PgPool,
    clickhouse: ClickHouse,
    teams: Teams,
    /// Since when a migration is being finished.
    finishing: Option<DateTime<Utc>>,
    say: &'a Say,
}

#[derive(Debug, Clone, Copy)]
pub enum Step {
    CopyEvents,
    /// The same for the end of the migration, which has begun at that time.
    LastEvents(DateTime<Utc>),
    CopyRecordings,
    /// The same for the end of the migration, which has begun at that time.
    LastRecordings(DateTime<Utc>),
    VerifyEvents,
    VerifyLastEvents(DateTime<Utc>),
    VerifyRecordings,
    /// Only what was copied since the last comparison, for the end of the migration.
    VerifyLastRecordings(DateTime<Utc>),
    CopyLogs,
    VerifyLogs,
}

/// Whether something was left out only because it may not have arrived here yet, so that
/// the same steps can do better a little later.
pub fn is_early(report: &Report) -> bool {
    let mut findings = report.findings.iter();
    findings.any(|found| found.accepted_at.is_none() && says_early(&found.finding.reason))
}

/// The same for the text of a finding.
pub fn says_early(text: &str) -> bool {
    let early = [
        recordings::RECENT.1,
        events::LOST_HERE.1,
        verify::LATE.1,
        logs::LATE.1,
    ];
    early.iter().any(|reason| text.contains(reason))
}

/// Now, by the clock of the source. What it stamps is compared with this, and the clock of the
/// computer that runs the tool can be minutes apart.
pub async fn source_time(source: &Source) -> Result<DateTime<Utc>> {
    #[derive(serde::Deserialize)]
    struct Clock {
        now: i64,
    }
    let sql = "SELECT toUnixTimestamp64Micro(now64(6)) AS now";
    let clock: Clock = source.clickhouse.query(sql).one().await?;
    Ok(from_micros(clock.now))
}

impl Step {
    pub fn name(self) -> &'static str {
        match self {
            Self::CopyEvents | Self::LastEvents(_) => events::STEP,
            Self::CopyRecordings | Self::LastRecordings(_) => recordings::STEP,
            Self::VerifyEvents | Self::VerifyLastEvents(_) => verify::STEP,
            Self::VerifyRecordings | Self::VerifyLastRecordings(_) => recordings::VERIFY,
            Self::CopyLogs => logs::STEP,
            Self::VerifyLogs => logs::VERIFY,
        }
    }
}

pub use logs::{Left, Stay};
pub use only_here::{List, OnlyHere, Sent};

/// For the way back: what is only here. `list` gets each event and recording.
pub async fn only_here(
    config: &Config,
    target: &app_core::config::Config,
    source: &Source,
    progress: &TargetProgress,
    say: &Say,
    list: &mut List<'_>,
) -> Result<Vec<OnlyHere>> {
    let history = open(config, target, source, progress, None, say).await?;
    only_here::find(&history, list).await
}

/// The same for logs and spans, which nothing sends there later.
pub async fn logs_only_here(
    config: &Config,
    target: &app_core::config::Config,
    source: &Source,
    progress: &TargetProgress,
    say: &Say,
) -> Result<Vec<Stay>> {
    let history = open(config, target, source, progress, None, say).await?;
    let teams = only_here::all_environments(&history).await?;
    logs::only_here(&history, &teams).await
}

/// Logs and spans that nobody has copied yet.
pub async fn logs_left(
    config: &Config,
    target: &app_core::config::Config,
    source: &Source,
    progress: &TargetProgress,
    say: &Say,
) -> Result<Vec<Left>> {
    let history = open(config, target, source, progress, None, say).await?;
    logs::left(&history).await
}

/// Sends the events that are only here to the old instance.
pub async fn send_back(
    config: &Config,
    target: &app_core::config::Config,
    source: &Source,
    progress: &TargetProgress,
    say: &Say,
) -> Result<Sent> {
    let history = open(config, target, source, progress, None, say).await?;
    only_here::send(&history).await
}

async fn open<'a>(
    config: &'a Config,
    target: &'a app_core::config::Config,
    source: &'a Source,
    progress: &'a TargetProgress,
    finishing: Option<DateTime<Utc>>,
    say: &'a Say,
) -> Result<History<'a>> {
    let postgres = progress.pool().clone();
    let person_table = config.posthog_setting("PERSON_TABLE_NAME");
    let schema = SourceSchema::read(source, person_table).await?;
    let teams = teams(source, &schema, &postgres).await?;
    Ok(History {
        clickhouse: ClickHouse::new(target.clickhouse.clone())?,
        config,
        target,
        source,
        schema,
        progress,
        postgres,
        teams,
        finishing,
        say,
    })
}

/// How many events clients have sent directly to the source since then.
pub async fn direct(
    config: &Config,
    target: &app_core::config::Config,
    source: &Source,
    progress: &TargetProgress,
    since: DateTime<Utc>,
    say: &Say,
) -> Result<u64> {
    let history = open(config, target, source, progress, None, say).await?;
    events::direct(&history, since).await
}

pub async fn run(
    config: &Config,
    target: &app_core::config::Config,
    source: &Source,
    progress: &TargetProgress,
    step: Step,
    say: &Say,
) -> Result<Report> {
    let started = Utc::now();
    let finishing = match step {
        Step::LastEvents(since)
        | Step::VerifyLastEvents(since)
        | Step::LastRecordings(since)
        | Step::VerifyLastRecordings(since) => Some(since),
        _ => None,
    };
    if matches!(step, Step::CopyEvents | Step::LastEvents(_)) {
        let forgotten = app_core::migration::forgotten_deletes(progress.pool()).await?;
        if forgotten > 0 {
            return Err(HistoryError::Other(format!(
                "{forgotten} persons were deleted here with their events, and their distinct ids \
                 are not remembered any more. Some of these events may come back. Repeat the \
                 deletes at the old instance and wait until it has done them, or accept it with \
                 `migrate copy --events --deleted-people-may-return`"
            )));
        }
    }
    let history = open(config, target, source, progress, finishing, say).await?;
    let section = match step {
        Step::CopyEvents | Step::LastEvents(_) => events::copy(&history).await,
        Step::CopyRecordings | Step::LastRecordings(_) => recordings::copy(&history).await,
        Step::VerifyEvents | Step::VerifyLastEvents(_) => verify::events(&history).await,
        Step::VerifyRecordings => recordings::verify(&history, false).await,
        Step::VerifyLastRecordings(_) => recordings::verify(&history, true).await,
        Step::CopyLogs => Box::pin(logs::copy(&history)).await,
        Step::VerifyLogs => Box::pin(logs::verify(&history)).await,
    };
    let mut section = section?;
    progress.finish(step.name()).await?;
    let mut findings = progress.findings().await?;
    findings.retain(|finding| finding.step == step.name());
    section.findings = findings.iter().map(|found| found.finding.clone()).collect();
    section.clean(&config.redactor());
    let name = &config.source_name;
    let mut report = Report::new(step.name(), name, started, vec![section], findings);
    report.paused_seconds = source.gate.paused().as_secs();
    Ok(report)
}

/// Environments are the same if they have the same token.
async fn teams(source: &Source, schema: &SourceSchema, target: &PgPool) -> Result<Teams> {
    let leaving = if schema.main.tables.contains_key("posthog_asyncdeletion") {
        "EXISTS (SELECT 1 FROM posthog_asyncdeletion d WHERE d.team_id = t.id \
         AND d.deletion_type = 0 AND d.delete_verified_at IS NULL)"
    } else {
        "false"
    };
    let sql = format!("SELECT t.id::bigint, t.api_token::text, {leaving} FROM posthog_team t");
    let there: Vec<(i64, String, bool)> = source.postgres.query(sql).all().await?;
    let here: Vec<(String, i64)> = sqlx::query_as("SELECT api_token, id FROM teams")
        .fetch_all(target)
        .await?;
    let here: BTreeMap<String, i64> = here.into_iter().collect();
    let mut teams = Teams::default();
    for (id, token, is_leaving) in there {
        if is_leaving {
            teams.leaving.insert(id);
        } else if let Some(team) = here.get(&token) {
            teams.copied.insert(id, TeamId(*team));
        } else {
            teams.missing.insert(id);
        }
    }
    Ok(teams)
}

const LONGEST_LOOK: std::time::Duration = std::time::Duration::from_secs(600);

impl History<'_> {
    fn say(&self, text: &str) {
        (self.say)(text);
    }

    /// How many rows of a day here ClickHouse may put into one block. `FINAL` fills its blocks
    /// by number only, and an event can have 25 MB: some hundred of them would be more than
    /// the whole server may use.
    async fn rows_at_once(&self, team: TeamId, day: &str) -> Result<u64> {
        const BLOCK_BYTES: u64 = 32 << 20;
        const MOST_ROWS: u64 = 8192;
        #[derive(Deserialize)]
        struct Row {
            largest: u64,
        }
        let rows = self.clickhouse.statement(
            "SELECT toUInt64(max(length(properties) + length(person_properties) + \
             length(elements_chain))) AS largest FROM events \
             WHERE team_id = {team:Int64} AND toDate(timestamp) = {day:Date}",
        );
        let rows = rows.param("team", team).param("day", day);
        let rows: Vec<Row> = rows.timeout(LONGEST_LOOK).rows().await?;
        let largest = rows.first().map_or(0, |row| row.largest);
        Ok((BLOCK_BYTES / largest.max(1)).clamp(1, MOST_ROWS))
    }

    fn events(&self) -> Result<&ChTable> {
        let table = self.schema.clickhouse.data("events");
        table.ok_or_else(|| HistoryError::Other("the source has no table with events".into()))
    }

    /// Says why an environment is not copied, or gives its id here. What is left out is
    /// noted with its number of things.
    fn team(&self, id: i64, things: &'static str, count: i64, notes: &mut Notes) -> Option<TeamId> {
        if let Some(team) = self.teams.copied.get(&id) {
            return Some(*team);
        }
        let item = format!("environment {id}");
        let (severity, reason) = if self.teams.leaving.contains(&id) {
            (
                Severity::Warning,
                "is being deleted at the source. Nothing of it is copied",
            )
        } else if self.teams.missing.contains(&id) {
            let reason = "is not here, so nothing of it was copied. Copy the projects first";
            (Severity::Blocker, reason)
        } else {
            let reason = "no longer exists at the source, but still has data. It is not copied";
            (Severity::Warning, reason)
        };
        notes.found.push(Finding {
            severity,
            entity: things.into(),
            item,
            reason: reason.into(),
            count,
            ids: Some(Fingerprint::of([id])),
        });
        None
    }

    async fn save_notes(&self, entity: &str, step: &str, notes: &Notes) -> Result<()> {
        let unit = Unit {
            completed_at: Some(Utc::now()),
            ..Unit::default()
        };
        let id = UnitId::new(entity, "notes");
        self.progress.save(&id, &unit, step, &notes.found).await?;
        Ok(())
    }
}

/// Room for the values of one list in the address of a request, which can have 64,000 bytes.
const ROOM: usize = 40_000;

/// At most so many bytes of a value once it is written into an address.
fn cost(text: &str) -> usize {
    let bytes = text.bytes().map(|byte| match byte {
        byte if byte.is_ascii_alphanumeric() => 1,
        b'-' | b'_' | b'.' => 1,
        b'\\' | b'\'' => 9,
        byte if byte.is_ascii_control() => 9,
        _ => 3,
    });
    // Quotes, a comma, and a time that can go with it.
    bytes.sum::<usize>() + 30
}

/// Cuts a list so that each part fits into one request. A value that does not fit alone is
/// left out: it is longer than any id that is stored.
fn fitting<T>(items: &[T], most: usize, text: impl Fn(&T) -> &str) -> Vec<&[T]> {
    let mut parts = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (n, item) in items.iter().enumerate() {
        let cost = cost(text(item));
        if n > start && (size + cost > ROOM || n - start >= most) {
            parts.push(&items[start..n]);
            (start, size) = (n, 0);
        }
        if cost > ROOM {
            start = n + 1;
        } else {
            size += cost;
        }
    }
    if start < items.len() {
        parts.push(&items[start..]);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_cut_so_that_they_fit() {
        let long = "ü".repeat(200);
        let ids: Vec<String> = (0..500).map(|n| format!("{n}{long}")).collect();
        let parts = fitting(&ids, 500, String::as_str);
        assert!(parts.len() > 10);
        assert_eq!(parts.concat(), ids);
        let fits = |part: &&[String]| part.iter().map(|id| cost(id)).sum::<usize>() <= ROOM;
        assert!(parts.iter().all(fits));
        assert_eq!(
            fitting(&ids[..7], 3, |_| "x")
                .iter()
                .map(|part| part.len())
                .sum::<usize>(),
            7
        );
        // One that fits nowhere does not take its neighbours with it.
        let ids = ["a".to_owned(), "%".repeat(ROOM), "b".to_owned()];
        assert_eq!(fitting(&ids, 500, String::as_str), [&ids[..1], &ids[2..]]);
        assert!(fitting(&[] as &[String], 5, String::as_str).is_empty());
    }
}

/// Findings that belong to a whole run.
#[derive(Default)]
struct Notes {
    found: Vec<Finding>,
}

/// Things that a unit has left out or changed, by reason. Saved with its position.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Tally(BTreeMap<String, Counted>);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Counted {
    severity: Severity,
    count: i64,
    ids: Fingerprint,
}

impl Tally {
    fn add(&mut self, reason: (Severity, &str), id: impl ToString) {
        self.add_many(reason, id, 1);
    }

    /// `id` stands for all of them.
    fn add_many(&mut self, (severity, reason): (Severity, &str), id: impl ToString, count: i64) {
        let id = Fingerprint::of([id]);
        let counted = self.0.entry(reason.to_owned()).or_insert(Counted {
            severity,
            count: 0,
            ids: Fingerprint(0),
        });
        counted.count += count;
        counted.ids = counted.ids.and(id);
    }

    fn findings(&self, entity: &str, item: &str) -> Vec<Finding> {
        let findings = self.0.iter().map(|(reason, counted)| Finding {
            severity: counted.severity,
            entity: entity.into(),
            item: item.into(),
            reason: reason.clone(),
            count: counted.count,
            ids: Some(counted.ids),
        });
        findings.collect()
    }
}

fn from_micros(micros: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_micros(micros).unwrap_or_default()
}

/// Rows of units per environment, for the report. Names of units start with it.
fn by_team(units: &BTreeMap<String, Unit>) -> BTreeMap<i64, [i64; 4]> {
    let mut teams: BTreeMap<i64, [i64; 4]> = BTreeMap::new();
    for (name, unit) in units {
        let Some(team) = name.split('/').next().and_then(|id| id.parse().ok()) else {
            continue;
        };
        let sums = teams.entry(team).or_default();
        for (sum, add) in sums
            .iter_mut()
            .zip([1, unit.read, unit.written, unit.skipped])
        {
            *sum += add;
        }
    }
    teams
}

fn copied_table(section: &mut Section, units: &BTreeMap<String, Unit>, things: &str) {
    let teams = by_team(units);
    let rows = teams.iter().map(|(team, sums)| {
        let mut row = vec![serde_json::json!(team)];
        row.extend(sums.iter().map(|sum| serde_json::json!(sum)));
        row
    });
    let columns = ["environment", "days", "read", "copied", "left out"];
    section.whole_table(things, &columns, rows.collect());
}
