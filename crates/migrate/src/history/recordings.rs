//! `migrate copy --recordings`: reads the blocks out of the object stores and writes them
//! with [`app_replay::import`]. The formats are in 5 of `docs/compat/migration`.
//!
//! One unit per environment and day of the first event. A finished day is read again only
//! if the source has more of its sessions since.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::Path;

use app_core::context::Context;
use app_core::ids::TeamId;
use app_replay::import::{
    ConsoleLog, Figures, ImportError, Kept, OldBlock, compare, event_hashes, has_others,
    import_again, split_windows,
};
use bytes::Bytes;
use chrono::{DateTime, TimeDelta, Utc};
use futures::StreamExt as _;
use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::value::RawValue;
use uuid::Uuid;

use super::{History, HistoryError, Notes, Result, Tally, by_team, copied_table, offline};
use crate::check::recordings::{key_of, parse_url};
use crate::progress::{Finding, Fingerprint, Progress as _, Severity, Unit, UnitId};
use crate::report::Section;
use crate::schema::ChTable;
use crate::source::{ReadOnlyStore, SourceError};

pub const STEP: &str = "copy recordings";
/// `<environment>/<day>`, or `<environment>/pinned`.
const DAYS: &str = "recordings";
/// Units of [`DAYS`] too, so that a cutover waits for them.
const RUN: &str = "run";
const VERIFIED: &str = "compared";
pub const VERIFY: &str = "verify recordings";
/// The same units for the comparison.
const COMPARED: &str = "verify_recordings";
/// Sessions in one query.
const PAGE: usize = 200;
/// Events in one call of the import.
const BATCH_BYTES: usize = 24 << 20;
const READS_AT_ONCE: usize = 8;
/// Larger blocks are read one by one.
const SMALL_READ: u64 = 4 << 20;
/// Of one recording, unpacked.
const LARGEST: usize = 512 << 20;
/// Of one block, unpacked. The source begins a new file after 100 MB for all recordings.
const LARGEST_BLOCK: usize = 160 << 20;
/// Of one file of an older format, unpacked.
const LARGEST_FILE: usize = 256 << 20;
/// Of one recording in memory. The rest waits in a file.
const HELD_BYTES: usize = 48 << 20;
/// Files of the older formats are put together to blocks of this size.
const PIECE_BYTES: usize = 32 << 20;
/// Of one block or file, as it is stored. Those of the source are a tenth of it at most.
pub const LARGEST_READ: u64 = 128 << 20;
/// Sessions of which the logs are read at once, and lines that one of them can have if all
/// of them are too many.
const LOGS_AT_ONCE: usize = 50;
const LOGS: (u64, u64) = (200_000, 256 << 20);
const MOST_LOGS: u64 = 50_000;
/// Files of one session in the format v1.
const MOST_FILES: usize = 20_000;

const INFO: Severity = Severity::Info;
const WARNING: Severity = Severity::Warning;
const DELETED: (Severity, &str) = (INFO, "left out: deleted at the source");
const EXPIRED: (Severity, &str) = (INFO, "left out: older than their retention");
const DELETED_HERE: (Severity, &str) = (INFO, "left out: deleted here");
const LOST: (Severity, &str) = (
    WARNING,
    "have neither blocks nor files, so they are already lost at the source",
);
const BLOCK_MISSING: (Severity, &str) = (
    WARNING,
    "have blocks that are in none of the stores. The rest of the recording was copied",
);
const BLOCK_DAMAGED: (Severity, &str) = (
    WARNING,
    "have blocks that cannot be unpacked. The rest of the recording was copied",
);
const BAD_URL: (Severity, &str) = (WARNING, "have a block with an address that makes no sense");
const UNEQUAL: (Severity, &str) = (
    WARNING,
    "have lists of blocks of different lengths. They were copied, but may not be complete",
);
const REFUSED: (Severity, &str) = (WARNING, "cannot be stored here. They were not copied");
const TOO_LONG: (Severity, &str) = (
    WARNING,
    "are longer than 512 MB. Only their first part was copied",
);
const LARGE_BLOCK: (Severity, &str) = (
    WARNING,
    "have a block of more than 160 MB, or a file of more than 256 MB (128 MB packed). The rest of \
     the recording was copied",
);
const TOO_MANY_LOGS: (Severity, &str) = (
    WARNING,
    "have more than 50,000 lines of the console, or very long ones. Not all of them were copied",
);
const NOT_READ: (Severity, &str) = (
    Severity::Blocker,
    "could not be read, since a store did not answer. Run the same command again",
);
const OVERLAP: (Severity, &str) = (
    INFO,
    "were also recorded here. Only what happened before that was copied",
);

/// Stored there so lately that our own part may still wait in the log. Copied now, it would
/// be there twice later.
pub const RECENT: (Severity, &str) = (
    WARNING,
    "are too recent: their part that came here may not be stored yet. Run `migrate copy \
     --recordings` again after MIGRATE_RECENT_MINUTES, which are 15 if not set",
);
/// Only while a migration is being finished, when all clients send here.
const NEW: (Severity, &str) = (
    INFO,
    "have parts that began after the end of the migration had begun. They come here directly",
);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DayCursor {
    /// Of the sessions of the day. Another one means that there is more.
    mark: String,
    after: String,
    tally: Tally,
    /// Something could not be read or copied yet, so the next run does the day again.
    is_open: bool,
    /// The comparison has found something, so the copy looks at what is here too.
    #[serde(default)]
    repair: bool,
}

#[derive(Debug, Deserialize)]
struct Day {
    team: i64,
    day: String,
    mark: String,
    sessions: i64,
}

#[derive(Debug, Default, Deserialize)]
struct Session {
    id: String,
    distinct_id: String,
    /// Milliseconds.
    start: i64,
    urls: Vec<String>,
    is_equal: u8,
    url: String,
    source: String,
    days: i64,
    clicks: i64,
    keys: i64,
    mouse: i64,
    logs: i64,
    warnings: i64,
    errors: i64,
    active: i64,
}

/// A recording that somebody has pinned: its copy in an old format or the url of a block.
#[derive(Debug, Clone, Default)]
struct Pinned {
    path: Option<String>,
    url: Option<String>,
}

struct Copier<'a> {
    history: &'a History<'a>,
    /// Only look whether everything is here.
    is_check: bool,
    context: Context,
    deleted: HashSet<(i64, String)>,
    pinned: BTreeMap<(i64, String), Pinned>,
    /// In a playlist at the source.
    kept: HashSet<(i64, String)>,
    /// In a playlist here, which keeps them from expiring.
    kept_here: HashSet<(TeamId, String)>,
    /// Sizes of objects by store and address. One object has blocks of many sessions.
    sizes: HashMap<(usize, String), Option<u64>>,
    /// For a comparison: when the day was copied.
    copied_at: Option<DateTime<Utc>>,
    /// For a copy: whether to replace what is not here as it is at the source.
    repair: bool,
}

const NOT_HERE: (Severity, &str) = (
    Severity::Blocker,
    "or parts of them are not here. The next `migrate copy --recordings` brings them",
);
const OTHER: (Severity, &str) = (
    Severity::Blocker,
    "are not here as they are at the source, or their files here are damaged",
);
const STILL_HERE: (Severity, &str) = (
    Severity::Blocker,
    "were deleted at the source, but are still here. The next `migrate copy --recordings` \
     deletes them",
);
const MORE: (Severity, &str) = (
    WARNING,
    "have copied parts here that the source does not have, or does not have any more",
);
/// What a comparison reports. The copy has noted all else.
const CHECKED: [(Severity, &str); 6] = [NOT_HERE, OTHER, STILL_HERE, MORE, NOT_READ, RECENT];

/// Copies, and has to be compared again after that.
pub async fn copy(history: &History<'_>) -> Result<Section> {
    go(history, false, false).await
}

/// Reads all recordings of the source again and compares them with what is here. `rest`:
/// only those days that were copied since they were compared.
pub async fn verify(history: &History<'_>, rest: bool) -> Result<Section> {
    let done = history.progress.units(DAYS).await?;
    if done.get(RUN).is_none_or(|unit| unit.completed_at.is_none()) {
        let text = "the copy has not run to its end: run `migrate copy --recordings` first";
        return Err(HistoryError::Other(text.into()));
    }
    go(history, true, rest).await
}

async fn go(history: &History<'_>, is_check: bool, rest: bool) -> Result<Section> {
    let mut section = Section::new("recordings", "Recordings");
    if history.source.stores.is_empty() {
        let text =
            "no object store of the source is configured: set MIGRATE_SOURCE_STORE_1_ENDPOINT";
        return Err(HistoryError::Other(text.into()));
    }
    app_core::migration::open(&history.postgres).await?;
    // So that a cutover waits for the end of the run, and for the comparison.
    let run = UnitId::new(DAYS, if is_check { VERIFIED } else { RUN });
    let step = if is_check { VERIFY } else { STEP };
    let progress = history.progress;
    progress.save(&run, &Unit::default(), step, &[]).await?;
    if !is_check {
        let compared = UnitId::new(DAYS, VERIFIED);
        progress
            .save(&compared, &Unit::default(), VERIFY, &[])
            .await?;
    } else if !rest {
        progress.forget(&[COMPARED]).await?;
    }
    let index = history.schema.clickhouse.data("session_replay_events");
    let mut copier = Copier {
        history,
        is_check,
        context: offline::context(history)?,
        deleted: deleted(history, index).await?,
        pinned: pinned(history).await?,
        kept: kept(history).await?,
        kept_here: sqlx::query_as::<_, (i64, String)>(
            "SELECT p.team_id, i.session_id FROM recording_playlist_items i \
             JOIN recording_playlists p ON p.id = i.playlist_id WHERE p.deleted_at IS NULL",
        )
        .fetch_all(&history.postgres)
        .await?
        .into_iter()
        .map(|(team, id)| (TeamId(team), id))
        .collect(),
        sizes: HashMap::new(),
        copied_at: None,
        repair: false,
    };
    let mut notes = Notes::default();
    let mut left: BTreeSet<(i64, String)> = copier.pinned.keys().cloned().collect();
    if let Some(index) = index {
        unreadable(history, index, &mut notes).await?;
        let done = history.progress.units(copier.entity()).await?;
        for day in days(history, index).await? {
            let Some(here) = history.team(day.team, "recordings", day.sessions, &mut notes) else {
                continue;
            };
            let old = done.get(&format!("{}/{}", day.team, day.day)).cloned();
            copier.day(index, here, &day, old).await?;
        }
        let known = known(history, index, &left).await?;
        left.retain(|session| !known.contains(session));
    }
    copier.pinned_only(left, &mut notes).await?;
    copier.deleted_since(index, &mut notes).await?;
    if is_check {
        history
            .save_notes("verify_recordings_notes", step, &notes)
            .await?;
    } else {
        old_tables(history, &mut notes);
        history.save_notes("recordings_notes", step, &notes).await?;
    }
    let done = Unit {
        completed_at: Some(Utc::now()),
        ..Unit::default()
    };
    progress.save(&run, &done, step, &[]).await?;
    let units = history.progress.units(copier.entity()).await?;
    if is_check {
        let teams = by_team(&units);
        let rows = teams
            .iter()
            .map(|(team, [_, _, same, wrong])| vec![json!(team), json!(same), json!(wrong)]);
        let columns = ["environment", "the same here", "not the same"];
        section.whole_table("Compared recordings", &columns, rows.collect());
    } else {
        copied_table(&mut section, &units, "Copied recordings");
        history.say("now run `migrate verify --recordings`");
    }
    Ok(section)
}

/// Formats from before the object stores, which have a short life in ClickHouse.
fn old_tables(history: &History<'_>, notes: &mut Notes) {
    let chunks = history.schema.clickhouse.data("session_recording_events");
    let chunks = chunks.and_then(|table| table.rows).unwrap_or_default();
    let rows = history.schema.postgres("posthog_sessionrecordingevent");
    let rows = rows.map_or(0, |table| table.rows_estimate.max(0));
    let chunks = i64::try_from(chunks).unwrap_or(i64::MAX);
    for (item, count) in [
        ("session_recording_events", chunks),
        ("posthog_sessionrecordingevent", rows),
    ] {
        if count > 0 {
            notes.found.push(Finding {
                severity: Severity::Warning,
                entity: "recordings".into(),
                item: item.into(),
                reason: "rows of recordings in a very old format. They were not copied".into(),
                count,
                ids: None,
            });
        }
    }
}

/// Counts sessions whose ids are no text. They are left out everywhere.
async fn unreadable(history: &History<'_>, index: &ChTable, notes: &mut Notes) -> Result<()> {
    #[derive(Deserialize)]
    struct Row {
        team: i64,
        count: i64,
    }
    let sql = format!(
        "SELECT team_id AS team, toInt64(uniq(session_id)) AS count FROM {} \
         WHERE NOT isValidUTF8(session_id) GROUP BY team ORDER BY team",
        index.path()
    );
    let rows: Vec<Row> = history.source.clickhouse.query(sql).all().await?;
    for Row { team, count } in rows {
        notes.found.push(Finding {
            severity: REFUSED.0,
            entity: "recordings".into(),
            item: format!("environment {team} ids"),
            reason: REFUSED.1.into(),
            count,
            ids: None,
        });
    }
    Ok(())
}

/// All of them, without a limit for the date: a delete is a row of its own on its own day.
async fn deleted(history: &History<'_>, index: Option<&ChTable>) -> Result<HashSet<(i64, String)>> {
    #[derive(Deserialize)]
    struct Row {
        team_id: i64,
        session_id: String,
    }
    let mut found = HashSet::new();
    if let Some(index) = index.filter(|index| index.has("is_deleted")) {
        let sql = format!(
            "SELECT DISTINCT team_id, session_id FROM {} WHERE is_deleted = 1 \
             AND isValidUTF8(session_id)",
            index.path()
        );
        let rows = history.source.clickhouse.query(sql).max_rows(20_000_000);
        let rows = rows.all::<Row>().await?.into_iter();
        found.extend(rows.map(|row| (row.team_id, row.session_id)));
    }
    if history.schema.has("posthog_sessionrecording", "deleted") {
        let sql = "SELECT team_id::bigint, session_id::text FROM posthog_sessionrecording \
                   WHERE deleted";
        let rows: Vec<(i64, String)> = history.source.postgres.query(sql).all().await?;
        found.extend(rows);
    }
    Ok(found)
}

async fn pinned(history: &History<'_>) -> Result<BTreeMap<(i64, String), Pinned>> {
    const TABLE: &str = "posthog_sessionrecording";
    let mut found: BTreeMap<_, Pinned> = BTreeMap::new();
    for column in ["object_storage_path", "full_recording_v2_path"] {
        if !history.schema.has(TABLE, column) {
            continue;
        }
        let sql = format!(
            "SELECT team_id::bigint, session_id::text, {column}::text FROM {TABLE} \
             WHERE {column} <> '' AND NOT coalesce(deleted, false)"
        );
        let rows: Vec<(i64, String, String)> = history.source.postgres.query(sql).all().await?;
        for (team, session, path) in rows {
            let pinned = found.entry((team, session)).or_default();
            if column == "object_storage_path" {
                pinned.path = Some(path);
            } else {
                pinned.url = Some(path);
            }
        }
    }
    Ok(found)
}

async fn kept(history: &History<'_>) -> Result<HashSet<(i64, String)>> {
    const ITEMS: &str = "posthog_sessionrecordingplaylistitem";
    const LISTS: &str = "posthog_sessionrecordingplaylist";
    let mut found = HashSet::new();
    let schema = &history.schema;
    let live = |table: &str, name: &str| {
        if schema.has(table, "deleted") {
            format!("NOT coalesce({name}.deleted, false)")
        } else {
            "true".to_owned()
        }
    };
    // The column has changed its name.
    for column in ["recording_id", "session_id"] {
        if !schema.has(ITEMS, column) || !schema.has(LISTS, "team_id") {
            continue;
        }
        let sql = format!(
            "SELECT p.team_id::bigint, i.{column}::text FROM {ITEMS} i \
             JOIN {LISTS} p ON p.id = i.playlist_id \
             WHERE i.{column} IS NOT NULL AND {} AND {}",
            live(ITEMS, "i"),
            live(LISTS, "p")
        );
        let rows: Vec<(i64, String)> = history.source.postgres.query(sql).all().await?;
        found.extend(rows);
    }
    Ok(found)
}

/// Days with recordings, by their first event. Their own days are not enough: a session
/// that goes on after midnight has rows on two.
async fn days(history: &History<'_>, index: &ChTable) -> Result<Vec<Day>> {
    let blocks = if index.has("block_urls") {
        "sum(length(block_urls))"
    } else {
        "0"
    };
    // With a longer retention, sessions that were left out can be copied.
    let days = if index.has("retention_period_days") {
        "ifNull(max(retention_period_days), 30)"
    } else {
        "30"
    };
    let sql = format!(
        "SELECT team_id AS team, toString(toDate(start)) AS day, count() AS sessions, \
         toString(sum(cityHash64(session_id, blocks, last, days))) AS mark FROM \
         (SELECT team_id, session_id, min(min_first_timestamp) AS start, \
         {blocks} AS blocks, max(max_last_timestamp) AS last, {days} AS days FROM {} \
         WHERE distinct_id != '' GROUP BY team_id, session_id) \
         GROUP BY team, day ORDER BY team, day",
        index.path()
    );
    Ok(history.source.clickhouse.query(sql).all().await?)
}

/// Which of the sessions are in the index.
async fn known(
    history: &History<'_>,
    index: &ChTable,
    sessions: &BTreeSet<(i64, String)>,
) -> Result<HashSet<(i64, String)>> {
    #[derive(Deserialize)]
    struct Row {
        team_id: i64,
        session_id: String,
    }
    let sessions: Vec<_> = sessions.iter().collect();
    let mut found = HashSet::new();
    for part in super::fitting(&sessions, 500, |(_, id)| id) {
        let sql = format!(
            "SELECT DISTINCT team_id, session_id FROM {} WHERE distinct_id != '' \
             AND session_id IN (SELECT arrayJoin({{ids:Array(String)}}))",
            index.path()
        );
        let query = history.source.clickhouse.query(sql);
        let query = query.param_array("ids", part.iter().map(|(_, id)| id.clone()));
        let rows = query.all::<Row>().await?.into_iter();
        found.extend(rows.map(|row| (row.team_id, row.session_id)));
    }
    Ok(found)
}

fn session_sql(index: &ChTable) -> String {
    let sum = |column: &str, name: &str| {
        if index.has(column) {
            format!("toInt64(sum({column})) AS {name}")
        } else {
            format!("toInt64(0) AS {name}")
        }
    };
    let first = |column: &str, name: &str, otherwise: &str| {
        if index.has(column) {
            format!("toValidUTF8(ifNull(argMinMerge({column}), '')) AS {name}")
        } else {
            format!("'{otherwise}' AS {name}")
        }
    };
    let blocks = if index.has("block_urls") {
        "arrayMap(block -> toValidUTF8(block.2), arraySort(block -> block.1, arrayZip(\
         arrayResize(groupArrayArray(block_first_timestamps), length(groupArrayArray(block_urls))), \
         groupArrayArray(block_urls)))) AS urls, \
         toUInt8(length(groupArrayArray(block_urls)) = length(groupArrayArray(block_first_timestamps)) \
         AND length(groupArrayArray(block_urls)) = length(groupArrayArray(block_last_timestamps))) \
         AS is_equal"
    } else {
        "CAST([] AS Array(String)) AS urls, toUInt8(1) AS is_equal"
    };
    let days = if index.has("retention_period_days") {
        "toInt64(ifNull(max(retention_period_days), 30)) AS days"
    } else {
        "toInt64(30) AS days"
    };
    let columns = [
        "session_id AS id".to_owned(),
        "toValidUTF8(anyIf(distinct_id, distinct_id != '')) AS distinct_id".to_owned(),
        "toUnixTimestamp64Milli(min(min_first_timestamp)) AS start".to_owned(),
        blocks.to_owned(),
        days.to_owned(),
        first("first_url", "url", ""),
        first("snapshot_source", "source", "web"),
        sum("click_count", "clicks"),
        sum("keypress_count", "keys"),
        sum("mouse_activity_count", "mouse"),
        sum("console_log_count", "logs"),
        sum("console_warn_count", "warnings"),
        sum("console_error_count", "errors"),
        sum("active_milliseconds", "active"),
    ];
    let path = index.path();
    format!(
        "SELECT {} FROM {path} WHERE team_id = {{team:Int64}} AND session_id > {{after:String}} \
         AND toDate(min_first_timestamp) >= {{day:Date}} - 1 AND session_id IN \
         (SELECT session_id FROM {path} WHERE team_id = {{team:Int64}} \
         AND toDate(min_first_timestamp) = {{day:Date}} AND session_id > {{after:String}} \
         AND isValidUTF8(session_id) AND distinct_id != '') AND distinct_id != '' GROUP BY session_id \
         HAVING toDate(min(min_first_timestamp)) = {{day:Date}} ORDER BY session_id LIMIT {PAGE}",
        columns.join(", ")
    )
}

/// Events of one window, with a name that is the same on every run.
struct Part {
    name: String,
    window: String,
    lines: Held,
    times: Times,
    /// When the source has stored it, in milliseconds, if its name says so.
    stored: Option<i64>,
}

/// Times of the events in a part, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Times {
    first: i64,
    last: i64,
    /// Not later than now: the clock of a client can be wrong.
    last_until_now: i64,
    /// Some events have no time.
    without: bool,
}

impl Times {
    fn of(lines: &[u8]) -> Self {
        let now = Utc::now().timestamp_millis();
        let mut times = Self {
            first: i64::MAX,
            last: i64::MIN,
            last_until_now: i64::MIN,
            without: false,
        };
        for line in lines.split_inclusive(|byte| *byte == b'\n') {
            let Some(time) = time_of(line) else {
                times.without = true;
                continue;
            };
            times.first = times.first.min(time);
            times.last = times.last.max(time);
            if time <= now {
                times.last_until_now = times.last_until_now.max(time);
            }
        }
        times
    }

    /// The first event before this time, or None if there is no event left. The recording
    /// begins at `start`, which counts for events without a time.
    fn first_before(&self, until: Option<i64>, start: i64) -> Option<i64> {
        let is_kept = self.first <= self.last && until.is_none_or(|until| self.first < until);
        if is_kept {
            Some(self.first)
        } else {
            self.without.then_some(start)
        }
    }
}

/// Where the lines of a part wait until they are written.
#[derive(Clone)]
enum Held {
    Memory(Bytes),
    /// Offset and length.
    File(u64, usize),
}

/// The lines of one recording. Those without room in memory are in a file without a name,
/// which is gone when this is.
#[derive(Default)]
struct Spool {
    file: Option<File>,
    end: u64,
    in_memory: usize,
}

impl Spool {
    fn hold(&mut self, folder: &Path, lines: Bytes) -> std::io::Result<Held> {
        if self.in_memory + lines.len() <= HELD_BYTES {
            self.in_memory += lines.len();
            return Ok(Held::Memory(lines));
        }
        let file = match &mut self.file {
            Some(file) => file,
            none => none.insert(tempfile::tempfile_in(folder)?),
        };
        file.seek(SeekFrom::Start(self.end))?;
        file.write_all(&lines)?;
        let held = Held::File(self.end, lines.len());
        self.end += lines.len() as u64;
        Ok(held)
    }

    fn read(&mut self, held: Held) -> std::io::Result<Bytes> {
        match (held, &mut self.file) {
            (Held::Memory(lines), _) => Ok(lines),
            (Held::File(start, length), Some(file)) => {
                let mut lines = vec![0; length];
                file.seek(SeekFrom::Start(start))?;
                file.read_exact(&mut lines)?;
                Ok(lines.into())
            }
            (Held::File(..), None) => Err(std::io::ErrorKind::NotFound.into()),
        }
    }
}

fn no_file(error: std::io::Error) -> HistoryError {
    let kind = error.kind();
    HistoryError::Other(format!("cannot use a temporary file in DATA_DIR: {kind}"))
}

fn cannot_read(error: &anyhow::Error) -> HistoryError {
    tracing::debug!(%error, "cannot read recordings");
    HistoryError::Other("the recordings of the target cannot be read".into())
}

/// What a page of recordings has given so far.
#[derive(Default)]
struct Page {
    /// What was wrong, each once.
    found: BTreeSet<((Severity, &'static str), String)>,
    /// Recordings that were not copied, or are not here as they should be.
    failed: BTreeSet<String>,
    /// The parts that recordings should have here.
    expected: HashMap<String, HashSet<Uuid>>,
    /// Parts without what was recorded here too.
    cut: HashSet<Uuid>,
    /// Parts that were read completely, so they can replace what is here.
    whole: HashSet<Uuid>,
    /// Recordings of which events are here that the source has lost. They stay as they are.
    longer: HashSet<String>,
}

/// What reading a recording has given.
#[derive(Default)]
struct Content {
    parts: Vec<Part>,
    spool: Spool,
    problems: Vec<(Severity, &'static str)>,
    /// A store did not answer.
    is_open: bool,
}

impl Content {
    /// A store has not given all of it. Nothing is taken: what is stored now would be the
    /// recording, and the next run could take it from elsewhere, or with other parts.
    fn not_read() -> Self {
        Self {
            problems: vec![NOT_READ],
            is_open: true,
            ..Self::default()
        }
    }

    /// There is a copy here, and what the source has now is not a part of it: it would be here
    /// in addition.
    fn stays() -> Self {
        Self {
            problems: vec![MORE],
            ..Self::default()
        }
    }

    fn has_one_of(&self, ids: &HashSet<Uuid>) -> bool {
        self.parts.iter().any(|part| ids.contains(&part.block_id()))
    }
}

impl Copier<'_> {
    fn entity(&self) -> &'static str {
        if self.is_check { COMPARED } else { DAYS }
    }

    fn step(&self) -> &'static str {
        if self.is_check { VERIFY } else { STEP }
    }

    async fn day(
        &mut self,
        index: &ChTable,
        here: TeamId,
        day: &Day,
        old: Option<Unit>,
    ) -> Result<()> {
        let history = self.history;
        let name = format!("{}/{}", day.team, day.day);
        let id = UnitId::new(self.entity(), &name);
        let mut unit = old.unwrap_or_default();
        let cursor = unit.cursor.take();
        let cursor = cursor.and_then(|cursor| serde_json::from_value::<DayCursor>(cursor).ok());
        let repair = cursor.as_ref().is_some_and(|cursor| cursor.repair);
        self.repair = repair;
        let mut cursor = match cursor {
            Some(cursor) if cursor.mark == day.mark && !cursor.is_open => {
                if unit.completed_at.is_some() {
                    return Ok(());
                }
                cursor
            }
            Some(cursor) if cursor.mark == day.mark && unit.completed_at.is_none() => cursor,
            _ => {
                unit = Unit::default();
                DayCursor {
                    mark: day.mark.clone(),
                    repair,
                    ..DayCursor::default()
                }
            }
        };
        if self.is_check {
            let copy = history.progress.unit(&UnitId::new(DAYS, &name)).await?;
            self.copied_at = copy.and_then(|copy| copy.completed_at);
        } else {
            // What was compared before does not count any more.
            let id = UnitId::new(COMPARED, &name);
            let open = Unit::default();
            history.progress.save(&id, &open, VERIFY, &[]).await?;
        }
        let sql = session_sql(index);
        loop {
            let query = history.source.clickhouse.query(sql.clone());
            let query = query
                .setting("prefer_column_name_to_alias", 1)
                .param("team", day.team)
                .param("day", &day.day)
                .param("after", &cursor.after);
            let sessions: Vec<Session> = query.all().await?;
            let is_last = sessions.len() < PAGE;
            if let Some(last) = sessions.last() {
                cursor.after.clone_from(&last.id);
            }
            unit.read += i64::try_from(sessions.len()).unwrap_or_default();
            let written = self
                .sessions(
                    day.team,
                    here,
                    sessions,
                    &mut cursor.tally,
                    &mut cursor.is_open,
                )
                .await?;
            if self.is_check {
                let wrong = self.report_only(&mut cursor.tally);
                unit.skipped = wrong;
                unit.written += written;
            } else {
                unit.written += written;
                unit.skipped = unit.read - unit.written;
            }
            unit.completed_at = is_last.then(Utc::now);
            unit.cursor = Some(json!(cursor));
            let findings = cursor
                .tally
                .findings("recordings", &format!("environment {}", day.team));
            history
                .progress
                .save(&id, &unit, self.step(), &findings)
                .await?;
            if is_last && self.is_check {
                if unit.skipped > 0 {
                    self.again(&name, day.team).await?;
                }
                history.say(&format!(
                    "environment {}, {}: {} recordings are the same, {} not",
                    day.team, day.day, unit.written, unit.skipped
                ));
                return Ok(());
            }
            if is_last {
                history.say(&format!(
                    "environment {}, {}: {} recordings copied, {} left out",
                    day.team, day.day, unit.written, unit.skipped
                ));
                return Ok(());
            }
        }
    }

    /// Leaves only what the comparison itself has found, and returns how many are wrong.
    fn report_only(&self, tally: &mut Tally) -> i64 {
        tally
            .0
            .retain(|reason, _| CHECKED.iter().any(|(_, known)| known == reason));
        let wrong = [NOT_HERE.1, OTHER.1].map(|why| tally.0.get(why).map_or(0, |it| it.count));
        wrong.iter().sum()
    }

    /// Lets the next copy do this day again.
    async fn again(&self, name: &str, team: i64) -> Result<()> {
        let progress = self.history.progress;
        let id = UnitId::new(DAYS, name);
        let Some(mut unit) = progress.unit(&id).await? else {
            return Ok(());
        };
        let cursor = unit.cursor.take();
        let cursor = cursor.and_then(|cursor| serde_json::from_value::<DayCursor>(cursor).ok());
        let mut cursor = cursor.unwrap_or_default();
        cursor.is_open = true;
        cursor.repair = true;
        unit.cursor = Some(json!(cursor));
        let findings = cursor
            .tally
            .findings("recordings", &format!("environment {team}"));
        progress.save(&id, &unit, STEP, &findings).await?;
        Ok(())
    }

    /// Pinned recordings that the index has forgotten: only their file is left.
    async fn pinned_only(
        &mut self,
        sessions: BTreeSet<(i64, String)>,
        notes: &mut Notes,
    ) -> Result<()> {
        let mut teams: BTreeMap<i64, Vec<Session>> = BTreeMap::new();
        for (team, id) in sessions {
            let session = Session {
                id,
                is_equal: 1,
                days: 30,
                source: "web".into(),
                ..Session::default()
            };
            teams.entry(team).or_default().push(session);
        }
        for (team, sessions) in teams {
            let count = i64::try_from(sessions.len()).unwrap_or(i64::MAX);
            let Some(here) = self.history.team(team, "recordings", count, notes) else {
                continue;
            };
            let (mut tally, mut is_open) = (Tally::default(), false);
            // They are read at each run, so nothing notes what a comparison has found.
            self.repair = true;
            let written = self.sessions(team, here, sessions, &mut tally, &mut is_open);
            let written = written.await?;
            let skipped = if self.is_check {
                self.report_only(&mut tally)
            } else {
                count - written
            };
            let unit = Unit {
                read: count,
                written,
                skipped,
                completed_at: Some(Utc::now()),
                ..Unit::default()
            };
            let id = UnitId::new(self.entity(), format!("{team}/pinned"));
            let findings = tally.findings("recordings", &format!("environment {team}"));
            let progress = self.history.progress;
            progress.save(&id, &unit, self.step(), &findings).await?;
        }
        Ok(())
    }

    /// Returns how many were copied, at least in part.
    async fn sessions(
        &mut self,
        team: i64,
        here: TeamId,
        sessions: Vec<Session>,
        tally: &mut Tally,
        is_open: &mut bool,
    ) -> Result<i64> {
        // Anybody can send any text as an id. PostHog takes only these today.
        let (sessions, bad): (Vec<_>, Vec<_>) =
            { sessions.into_iter() }.partition(|session| app_replay::is_session_id(&session.id));
        for session in bad {
            tally.add(REFUSED, &session.id);
        }
        let ids: Vec<String> = sessions.iter().map(|session| session.id.clone()).collect();
        let starts = self.live_starts(here, &ids).await?;
        let before = self.copied(here, &ids).await?;
        let nothing = HashSet::new();
        let mut logs = HashMap::new();
        let mut copied: i64 = 0;
        let mut page = Page::default();
        // Recordings that the copy may have left for later: see [`RECENT`].
        let mut left = HashSet::new();
        let recent = TimeDelta::from_std(self.history.config.limits.recent).unwrap_or_default();
        let settled = self.copied_at.map(|at| (at - recent).timestamp_millis());
        let (mut batch, mut size) = (Vec::new(), 0);
        for (n, session) in sessions.into_iter().enumerate() {
            if n % LOGS_AT_ONCE == 0 {
                let next = &ids[n..ids.len().min(n + LOGS_AT_ONCE)];
                let cut;
                (logs, cut) = self.console_logs(team, next).await?;
                for id in cut {
                    tally.add(TOO_MANY_LOGS, id);
                }
            }
            let key = (team, session.id.clone());
            let start = DateTime::from_timestamp_millis(session.start).unwrap_or_default();
            // The limits of the type: some sources have retentions of many years.
            let days = TimeDelta::try_days(session.days).unwrap_or(TimeDelta::days(36_500));
            let expires = start.checked_add_signed(days);
            let mut expires = expires.unwrap_or(DateTime::<Utc>::MAX_UTC);
            let is_pinned = self.pinned.contains_key(&key);
            if self.deleted.contains(&key) {
                tally.add(DELETED, &session.id);
                continue;
            }
            if is_pinned || self.kept.contains(&key) {
                // Without a playlist here it would expire at once.
                if !self.kept_here.contains(&(here, session.id.clone())) {
                    expires = DateTime::<Utc>::MAX_UTC;
                }
            } else if expires < Utc::now() {
                tally.add(EXPIRED, &session.id);
                continue;
            }
            let before = before.get(&session.id).unwrap_or(&nothing);
            let mut content = self.read(team, before, &session).await?;
            *is_open |= content.is_open;
            // In the older formats a part begins where the one before ends, so with a file less
            // all of them are others. The blocks of today have names of their own.
            if (self.is_check || self.repair)
                && content.parts.iter().any(|part| part.stored.is_none())
                && self
                    .is_longer(here, &session.id, before, &mut content)
                    .await?
            {
                page.longer.insert(session.id.clone());
            }
            let live = starts.get(&session.id);
            if self.history.target.mirror.is_some() {
                let stored = |part: &Part| part.stored.unwrap_or(part.times.last_until_now);
                let is_left = |part| settled.is_some_and(|settled| stored(part) > settled);
                if content.parts.iter().any(is_left) {
                    left.insert(session.id.clone());
                }
                let late = late(&content.parts, live, self.history.config.limits.recent);
                let since = self.history.finishing.map(|time| time.timestamp_millis());
                let is_new = |window: &str| {
                    let first = late.get(window).copied().flatten();
                    since.is_some_and(|since| first.is_some_and(|first| first > since))
                };
                if late.keys().any(|window| !is_new(window)) {
                    tally.add(RECENT, &session.id);
                    *is_open = true;
                    continue;
                }
                if !late.is_empty() {
                    tally.add(NEW, &session.id);
                    content.parts.retain(|part| !is_new(&part.window));
                }
            }
            let is_whole = content.problems.is_empty();
            for problem in content.problems {
                tally.add(problem, &session.id);
            }
            if session.is_equal == 0 {
                tally.add(UNEQUAL, &session.id);
            }
            let mut logs = logs.remove(&session.id);
            let (firsts, is_cut) = firsts(&session, &content.parts, live);
            if is_cut {
                tally.add(OVERLAP, &session.id);
            }
            // The source has its figures for the whole recording only, so one block has them.
            let first = { firsts.iter().flatten().min() }
                .and_then(|first| firsts.iter().position(|other| *other == Some(*first)));
            let Some(first) = first else {
                continue;
            };
            copied += 1;
            let ids = content.parts.iter().zip(&firsts);
            let ids = ids.filter(|(_, first)| first.is_some());
            page.expected.insert(
                session.id.clone(),
                ids.map(|(part, _)| part.block_id()).collect(),
            );
            for (n, part) in content.parts.into_iter().enumerate() {
                let Some(start) = firsts[n] else { continue };
                let until = live.and_then(|windows| windows.get(&part.window)).copied();
                let id = part.block_id();
                if until.is_some_and(|until| part.times.last >= until) {
                    page.cut.insert(id);
                }
                // A block of today's format is read as a whole or not at all.
                if is_whole || part.stored.is_some() {
                    page.whole.insert(id);
                }
                let mut block =
                    part.into_block(here, &session, start, until, &mut content.spool)?;
                block.expires_at = expires;
                if n == first {
                    block.first_url.clone_from(&session.url);
                    block.console_logs = logs.take().unwrap_or_default();
                    // Of a recording that goes on here they would count twice.
                    if !is_cut {
                        block.figures = session.figures(block.figures.event_count);
                    }
                }
                size += block.lines.len();
                batch.push(block);
                if size >= BATCH_BYTES {
                    let batch = std::mem::take(&mut batch);
                    self.write(batch, &mut page).await?;
                    size = 0;
                }
            }
        }
        self.write(batch, &mut page).await?;
        for (reason, session) in &page.found {
            let is_known = *reason == OTHER && page.found.contains(&(NOT_HERE, session.clone()));
            if *reason == NOT_HERE && left.contains(session) {
                tally.add(RECENT, session);
                *is_open = true;
            } else if !is_known {
                tally.add(*reason, session);
            }
        }
        Ok(copied - i64::try_from(page.failed.len()).unwrap_or_default())
    }

    /// Whether events of an earlier copy are here that the source does not have any more.
    async fn is_longer(
        &self,
        here: TeamId,
        session: &str,
        before: &HashSet<Uuid>,
        content: &mut Content,
    ) -> Result<bool> {
        let mut known = HashSet::new();
        for part in &content.parts {
            let lines = content.spool.read(part.lines.clone()).map_err(no_file)?;
            known.extend(event_hashes(&lines));
        }
        let blocks = before.iter().copied();
        let found = has_others(&self.context, here, session, blocks, &known).await;
        found.map_err(|error| cannot_read(&error))
    }

    /// What is here of the blocks.
    async fn kept(&self, blocks: &[OldBlock]) -> Result<Vec<Kept>> {
        let kept = compare(&self.context, blocks).await;
        kept.map_err(|error| cannot_read(&error))
    }

    async fn compare(&self, mut blocks: Vec<OldBlock>, page: &mut Page) -> Result<()> {
        #[derive(Deserialize)]
        struct Row {
            session_id: String,
            block_id: Uuid,
        }
        let gone: HashSet<String> = self.deleted_here(&blocks).await?.into_iter().collect();
        blocks.retain(|block| !gone.contains(&block.session_id));
        page.failed.extend(gone);
        let Some(team) = blocks.first().map(|block| block.team_id) else {
            return Ok(());
        };
        let kept = self.kept(&blocks).await?;
        for (block, kept) in blocks.iter().zip(kept) {
            let reason = match kept {
                Kept::Same => continue,
                Kept::Missing => NOT_HERE,
                // The source can lose old files, and then this is the better copy.
                Kept::More if !page.cut.contains(&block.block_id) => {
                    page.found.insert((MORE, block.session_id.clone()));
                    continue;
                }
                Kept::Other if page.longer.contains(&block.session_id) => {
                    page.found.insert((MORE, block.session_id.clone()));
                    continue;
                }
                Kept::Other | Kept::More => OTHER,
            };
            page.found.insert((reason, block.session_id.clone()));
            page.failed.insert(block.session_id.clone());
        }
        let sessions = blocks.iter().map(|block| block.session_id.as_str());
        let sessions: BTreeSet<&str> = sessions.collect();
        let sessions: Vec<&str> = sessions.into_iter().collect();
        for part in sessions.chunks(500) {
            let rows = self.history.clickhouse.statement(
                "SELECT session_id, block_id FROM replay_blocks FINAL \
                 WHERE team_id = {team:Int64} AND session_id IN {ids:Array(String)} \
                 AND version = 0 AND is_deleted = 0",
            );
            let rows = rows.param("team", team).param_array("ids", part);
            for row in rows.rows::<Row>().await? {
                let known = page.expected.get(&row.session_id);
                if !known.is_some_and(|known| known.contains(&row.block_id)) {
                    page.found.insert((MORE, row.session_id));
                }
            }
        }
        Ok(())
    }

    /// Blocks that are here in another way than at the source, and can be replaced.
    async fn to_replace(&self, blocks: &[OldBlock], page: &Page) -> Result<HashSet<Uuid>> {
        if !self.repair || blocks.is_empty() {
            return Ok(HashSet::new());
        }
        let kept = self.kept(blocks).await?;
        let ids = blocks.iter().zip(kept);
        let ids = ids.filter(|(block, _)| !page.longer.contains(&block.session_id));
        let ids = ids.map(|(block, kept)| (block.block_id, kept));
        let ids = ids.filter(|(id, kept)| match kept {
            Kept::Other => page.whole.contains(id),
            Kept::More => page.whole.contains(id) && page.cut.contains(id),
            Kept::Same | Kept::Missing => false,
        });
        Ok(ids.map(|(id, _)| id).collect())
    }

    async fn write(&self, mut blocks: Vec<OldBlock>, page: &mut Page) -> Result<()> {
        if self.is_check {
            return self.compare(blocks, page).await;
        }
        let again = self.to_replace(&blocks, page).await?;
        while !blocks.is_empty() {
            match import_again(&self.context, blocks.clone(), &again).await {
                Ok(report) => {
                    if report.deleted > 0 {
                        for session in self.deleted_here(&blocks).await? {
                            page.found.insert((DELETED_HERE, session.clone()));
                            page.failed.insert(session);
                        }
                    }
                    break;
                }
                Err(ImportError::Invalid { block_id, .. }) => {
                    let bad = blocks.iter().find(|block| block.block_id == block_id);
                    let Some(session) = bad.map(|block| block.session_id.clone()) else {
                        break;
                    };
                    blocks.retain(|block| block.session_id != session);
                    page.found.insert((REFUSED, session.clone()));
                    page.failed.insert(session);
                }
                Err(ImportError::Failed(error)) => {
                    tracing::debug!(%error, "cannot store recordings");
                    let text =
                        "the target did not store recordings: its database or its files failed";
                    return Err(HistoryError::Other(text.into()));
                }
            }
        }
        Ok(())
    }

    async fn deleted_here(&self, blocks: &[OldBlock]) -> Result<Vec<String>> {
        let Some(team) = blocks.first().map(|block| block.team_id) else {
            return Ok(vec![]);
        };
        let ids: BTreeSet<&str> = blocks
            .iter()
            .map(|block| block.session_id.as_str())
            .collect();
        let sql = "SELECT session_id FROM recording_deletions WHERE team_id = $1 \
                   AND session_id = ANY($2)";
        let rows = sqlx::query_scalar(sql)
            .bind(team)
            .bind(ids.into_iter().collect::<Vec<_>>());
        Ok(rows.fetch_all(&self.history.postgres).await?)
    }

    /// When each window began to be recorded here, by session. From then on the source has
    /// the same events from our mirror. 7.5.
    async fn live_starts(
        &self,
        team: TeamId,
        sessions: &[String],
    ) -> Result<HashMap<String, HashMap<String, i64>>> {
        #[derive(Deserialize)]
        struct Row {
            session_id: String,
            window_id: String,
            start: i64,
        }
        let mut found: HashMap<String, HashMap<String, i64>> = HashMap::new();
        if sessions.is_empty() {
            return Ok(found);
        }
        let rows = self.history.clickhouse.statement(
            "SELECT session_id, window_id, toUnixTimestamp64Milli(min(first_timestamp)) AS start \
             FROM replay_blocks FINAL WHERE team_id = {team:Int64} \
             AND session_id IN {ids:Array(String)} AND version > 0 AND is_deleted = 0 \
             GROUP BY session_id, window_id",
        );
        let rows = rows.param("team", team).param_array("ids", sessions);
        for row in rows.rows::<Row>().await? {
            let session = found.entry(row.session_id).or_default();
            session.insert(row.window_id, row.start);
        }
        Ok(found)
    }

    /// By session, and the sessions of which some are left out.
    async fn console_logs(
        &self,
        team: i64,
        sessions: &[String],
    ) -> Result<(HashMap<String, Vec<ConsoleLog>>, Vec<String>)> {
        let (mut found, mut cut) = (HashMap::new(), Vec::new());
        let mut parts = vec![sessions];
        while let Some(part) = parts.pop() {
            match self.logs_of(team, part, false).await {
                Ok(logs) => found.extend(logs),
                Err(HistoryError::Source(error)) if error.is_limit() && part.len() > 1 => {
                    let (first, second) = part.split_at(part.len() / 2);
                    parts.extend([second, first]);
                }
                Err(HistoryError::Source(error)) if error.is_limit() => {
                    cut.extend_from_slice(part);
                    match self.logs_of(team, part, true).await {
                        Ok(logs) => found.extend(logs),
                        Err(HistoryError::Source(error)) if error.is_limit() => {}
                        Err(error) => return Err(error),
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok((found, cut))
    }

    async fn logs_of(
        &self,
        team: i64,
        sessions: &[String],
        is_cut: bool,
    ) -> Result<HashMap<String, Vec<ConsoleLog>>> {
        #[derive(Deserialize)]
        struct Row {
            session_id: String,
            timestamp: i64,
            level: String,
            message: String,
        }
        let mut found: HashMap<String, Vec<ConsoleLog>> = HashMap::new();
        let Some(table) = self.history.schema.clickhouse.data("log_entries") else {
            return Ok(found);
        };
        if sessions.is_empty() {
            return Ok(found);
        }
        let (message, limit) = if is_cut {
            let limit = format!("LIMIT {MOST_LOGS}");
            ("toValidUTF8(substring(message, 1, 4000))", limit)
        } else {
            ("toValidUTF8(message)", String::new())
        };
        let sql = format!(
            "SELECT log_source_id AS session_id, \
             toUnixTimestamp64Milli(toDateTime64(timestamp, 3)) AS timestamp, \
             toString(level) AS level, {message} AS message FROM {} \
             WHERE team_id = {{team:Int64}} AND log_source = 'session_replay' \
             AND log_source_id IN (SELECT arrayJoin({{ids:Array(String)}})) \
             ORDER BY session_id, timestamp, message {limit}",
            table.path()
        );
        let query = self.history.source.clickhouse.query(sql);
        let query = query
            .setting("prefer_column_name_to_alias", 1)
            .param("team", team)
            .max_rows(LOGS.0)
            .max_bytes(LOGS.1)
            .param_array("ids", sessions.iter().cloned());
        for row in query.all::<Row>().await? {
            let level = match row.level.to_ascii_lowercase().as_str() {
                "error" => "error",
                "warn" | "warning" => "warn",
                _ => "info",
            };
            found.entry(row.session_id).or_default().push(ConsoleLog {
                timestamp: row.timestamp,
                level,
                message: row.message,
            });
        }
        Ok(found)
    }

    /// The parts of these recordings that an earlier copy has brought.
    async fn copied(
        &self,
        here: TeamId,
        sessions: &[String],
    ) -> Result<HashMap<String, HashSet<Uuid>>> {
        #[derive(Deserialize)]
        struct Row {
            session_id: String,
            block_id: Uuid,
        }
        let mut found: HashMap<String, HashSet<Uuid>> = HashMap::new();
        for part in sessions.chunks(500) {
            let rows = self.history.clickhouse.statement(
                "SELECT session_id, block_id FROM replay_blocks FINAL \
                 WHERE team_id = {team:Int64} AND session_id IN {ids:Array(String)} \
                 AND version = 0 AND is_deleted = 0",
            );
            let rows = rows.param("team", here).param_array("ids", part);
            for row in rows.rows::<Row>().await? {
                found
                    .entry(row.session_id)
                    .or_default()
                    .insert(row.block_id);
            }
        }
        Ok(found)
    }

    /// A recording can be at the source in more than one form, and the parts of each have other
    /// names. So it stays with the form that an earlier copy has taken, or it would be here
    /// twice. `before`: the parts of that copy.
    async fn read(
        &mut self,
        team: i64,
        before: &HashSet<Uuid>,
        session: &Session,
    ) -> Result<Content> {
        let fits = |content: &Content| before.is_empty() || content.has_one_of(before);
        let pinned = self.pinned.get(&(team, session.id.clone())).cloned();
        let pinned = pinned.unwrap_or_default();
        let mut urls: Vec<&str> = session.urls.iter().map(String::as_str).collect();
        urls.retain(|url| !url.is_empty());
        let urls_of_pin: Vec<&str> = pinned.url.iter().map(String::as_str).collect();
        let mut content = self.blocks(&urls).await?;
        if !urls_of_pin.is_empty() {
            if content.is_open {
                return Ok(Content::not_read());
            }
            // The copy that somebody pinned is the whole recording. It counts if the blocks
            // are not all there, which is so once they have expired.
            let is_whole = !content.parts.is_empty() && content.problems.is_empty();
            let is_taken = if before.is_empty() {
                is_whole
            } else {
                content.has_one_of(before)
            };
            if is_taken {
                return Ok(content);
            }
            let copy = self.blocks(&urls_of_pin).await?;
            if copy.is_open {
                return Ok(Content::not_read());
            }
            if !copy.parts.is_empty() && fits(&copy) {
                return Ok(copy);
            }
        }
        if !content.parts.is_empty() || content.is_open {
            return Ok(if content.parts.is_empty() || fits(&content) {
                content
            } else if content.is_open {
                Content::not_read()
            } else {
                Content::stays()
            });
        }
        let v1 = format!(
            "session_recordings/team_id/{team}/session_id/{}",
            session.id
        );
        let mut is_other = false;
        for path in pinned.path.as_deref().into_iter().chain([v1.as_str()]) {
            let mut files = self.files(key_of(path)).await?;
            if files.is_open || !files.parts.is_empty() && fits(&files) {
                return Ok(files);
            }
            is_other |= !files.parts.is_empty();
            content.problems.append(&mut files.problems);
        }
        if is_other {
            return Ok(Content::stays());
        }
        if content.problems.is_empty() {
            content.problems.push(LOST);
        }
        Ok(content)
    }

    /// Blocks of the format v2, in the order of the list.
    async fn blocks(&mut self, urls: &[&str]) -> Result<Content> {
        let mut content = Content::default();
        let mut wanted = Vec::new();
        for url in urls {
            let Some((bucket, key, range)) = parse_url(url) else {
                content.problems.push(BAD_URL);
                continue;
            };
            if range.end.saturating_sub(range.start) > LARGEST_READ {
                content.problems.push(BLOCK_DAMAGED);
                continue;
            }
            let mut stores = Vec::new();
            for (index, store) in self.history.source.stores.iter().enumerate() {
                let name = (index, format!("{bucket}/{key}"));
                let size = if let Some(size) = self.sizes.get(&name) {
                    *size
                } else {
                    let size = match store.size(bucket, key).await {
                        Ok(size) => size,
                        Err(error) if error.is_fatal() => return Err(error.into()),
                        Err(_) => {
                            content.is_open = true;
                            continue;
                        }
                    };
                    if self.sizes.len() > 200_000 {
                        self.sizes.clear();
                    }
                    self.sizes.insert(name, size);
                    size
                };
                // A shorter object was not copied completely.
                if size.is_some_and(|size| size >= range.end) {
                    stores.push(store.clone());
                }
            }
            wanted.push((
                (*url).to_owned(),
                bucket.to_owned(),
                key.to_owned(),
                range,
                stores,
            ));
        }
        let is_small = |range: &std::ops::Range<u64>| range.end - range.start <= SMALL_READ;
        let at_once = if wanted.iter().all(|(_, _, _, range, _)| is_small(range)) {
            READS_AT_ONCE
        } else {
            1
        };
        let reads = wanted
            .into_iter()
            .map(|(url, bucket, key, range, stores)| async move {
                let mut problem = BLOCK_MISSING;
                let mut stores = stores.into_iter();
                while let Some(store) = stores.next() {
                    match store.read(&bucket, &key, range.clone()).await {
                        // Unpacked only when it is its turn, or eight would be in memory.
                        Ok(data) if snap::raw::decompress_len(&data).is_ok() => {
                            return Ok((url, Ok((data, bucket, key, range, stores))));
                        }
                        Ok(_) => problem = BLOCK_DAMAGED,
                        Err(error) if error.is_fatal() => return Err(error),
                        Err(_) => problem = NOT_READ,
                    }
                }
                Ok((url, Err(problem)))
            });
        let mut reads = futures::stream::iter(reads).buffered(at_once);
        let mut problems = BTreeSet::new();
        let mut size = 0;
        while let Some(read) = reads.next().await {
            let (url, data) = read?;
            let read = match data {
                Err(problem) => Err(problem),
                Ok((data, bucket, key, range, stores)) => {
                    let length = snap::raw::decompress_len(&data).unwrap_or(0);
                    if length > LARGEST_BLOCK {
                        Err(LARGE_BLOCK)
                    } else if size + length > LARGEST {
                        Err(TOO_LONG)
                    } else {
                        size += length;
                        let mut windows = decode(data).ok_or(BLOCK_DAMAGED);
                        // It can be whole in another store.
                        for store in stores {
                            if windows.is_ok() {
                                break;
                            }
                            match store.read(&bucket, &key, range.clone()).await {
                                Ok(data) => windows = decode(data).ok_or(BLOCK_DAMAGED),
                                Err(error) if error.is_fatal() => return Err(error.into()),
                                Err(_) => windows = Err(NOT_READ),
                            }
                        }
                        windows
                    }
                }
            };
            match (url, read) {
                (_, Err(TOO_LONG)) => {
                    problems.insert(TOO_LONG);
                    break;
                }
                (url, Ok(windows)) => {
                    let stored = parse_url(&url).and_then(|(_, key, _)| stored(key));
                    for (window, lines) in windows {
                        let folder = &self.history.target.data_dir;
                        content.parts.push(Part {
                            name: format!("{url}#{window}"),
                            window,
                            times: Times::of(&lines),
                            lines: content.spool.hold(folder, lines).map_err(no_file)?,
                            stored,
                        });
                    }
                }
                (_, Err(problem)) => {
                    content.is_open |= problem == NOT_READ;
                    problems.insert(problem);
                }
            }
        }
        if content.is_open {
            // It may be in the store that did not answer.
            problems.remove(&BLOCK_MISSING);
            problems.insert(NOT_READ);
        }
        content.problems.extend(problems);
        content.problems.dedup();
        Ok(content)
    }

    /// Files of the formats v1 and LTS: one file, or all under a prefix. 5.4 and 5.5.
    async fn files(&self, path: &str) -> Result<Content> {
        let mut content = Content::default();
        let mut is_open = false;
        let time = self.history.config.limits.listing_time;
        for store in &self.history.source.stores {
            for bucket in store.buckets() {
                let keys = match keys(store, bucket, path, time).await {
                    Ok(keys) => keys,
                    Err(error) if error.is_fatal() => return Err(error.into()),
                    Err(_) => {
                        is_open = true;
                        continue;
                    }
                };
                if keys.is_empty() {
                    continue;
                }
                let mut windows = Windows::new(path, &self.history.target.data_dir);
                let mut problems = BTreeSet::new();
                for (key, size) in keys {
                    if size > LARGEST_READ {
                        problems.insert(LARGE_BLOCK);
                        continue;
                    }
                    if windows.bytes > LARGEST {
                        problems.insert(TOO_LONG);
                        break;
                    }
                    match store.read(bucket, &key, 0..size).await {
                        Ok(data) => problems.extend(windows.add(data)?.err()),
                        Err(error) if error.is_fatal() => return Err(error.into()),
                        Err(_) => return Ok(Content::not_read()),
                    }
                }
                // Another store, which did not answer, may have more of the files.
                if is_open {
                    return Ok(Content::not_read());
                }
                windows.flush()?;
                if windows.parts.is_empty() {
                    content.problems.extend(problems);
                    continue;
                }
                return Ok(Content {
                    parts: windows.parts,
                    spool: windows.spool,
                    problems: problems.into_iter().collect(),
                    is_open: false,
                });
            }
        }
        if is_open {
            return Ok(Content::not_read());
        }
        Ok(content)
    }

    /// Removes recordings here that were deleted there while we copied, and those that a
    /// copy has brought here before.
    /// A comparison only counts them.
    async fn deleted_since(&self, index: Option<&ChTable>, notes: &mut Notes) -> Result<()> {
        #[derive(Deserialize)]
        struct Row {
            session_id: String,
        }
        let mut teams: BTreeMap<TeamId, Vec<String>> = BTreeMap::new();
        for (team, session) in deleted(self.history, index).await? {
            // Nothing with another id is stored here, and it would hold up the deletion.
            if !app_replay::is_session_id(&session) {
                continue;
            }
            if let Some(here) = self.history.teams.copied.get(&team) {
                teams.entry(*here).or_default().push(session);
            }
        }
        for (team, sessions) in teams {
            let mut left: Vec<String> = Vec::new();
            for part in sessions.chunks(500) {
                let rows = self.history.clickhouse.statement(
                    "SELECT DISTINCT session_id FROM replay_blocks FINAL \
                     WHERE team_id = {team:Int64} AND session_id IN {ids:Array(String)} \
                     AND is_deleted = 0",
                );
                let rows = rows.param("team", team).param_array("ids", part);
                let rows = rows.rows::<Row>().await?.into_iter();
                let ids: Vec<String> = rows.map(|row| row.session_id).collect();
                if ids.is_empty() {
                    continue;
                }
                if self.is_check {
                    left.extend(ids);
                    continue;
                }
                let deleted = app_replay::delete_recordings(&self.context, team, ids).await;
                deleted.map_err(|_| {
                    HistoryError::Other("the target did not delete recordings".into())
                })?;
            }
            if !left.is_empty() {
                notes.found.push(Finding {
                    severity: STILL_HERE.0,
                    entity: "recordings".into(),
                    item: format!("environment {team} here"),
                    reason: STILL_HERE.1.into(),
                    count: i64::try_from(left.len()).unwrap_or(i64::MAX),
                    ids: Some(Fingerprint::of(left)),
                });
            }
        }
        Ok(())
    }
}

/// The files of a path, which is one file or a directory, with their sizes.
async fn keys(
    store: &ReadOnlyStore,
    bucket: &str,
    path: &str,
    time: std::time::Duration,
) -> Result<Vec<(String, u64)>, SourceError> {
    if let Some(size) = store.size(bucket, path).await? {
        return Ok(vec![(path.to_owned(), size)]);
    }
    let listing = match store.list(bucket, path, MOST_FILES, time).await {
        // Not each store has each bucket.
        Err(error) if error.is_missing() => return Ok(Vec::new()),
        listing => listing?,
    };
    if listing.cut && listing.objects.len() < MOST_FILES {
        // It took too long, and the names that are missing can be any.
        let server = format!("object store {}", store.name());
        return Err(SourceError::TimedOut { server });
    }
    let mut keys: Vec<(String, u64)> = listing
        .objects
        .into_iter()
        .map(|object| (object.key, object.size))
        .collect();
    // Their names begin with the time of the first event.
    keys.sort();
    Ok(keys)
}

/// Unpacks a block of the format v2.
fn decode(data: Bytes) -> Option<Vec<(String, Bytes)>> {
    if snap::raw::decompress_len(&data).ok()? > LARGEST_BLOCK {
        return None;
    }
    let text = snap::raw::Decoder::new().decompress_vec(&data).ok()?;
    drop(data);
    split_windows(&text).filter(|windows| !windows.is_empty())
}

/// Files of the older formats, put together to parts as in blocks of the format v2.
struct Windows<'a> {
    path: &'a str,
    folder: &'a Path,
    open: BTreeMap<String, Window>,
    /// Of all windows, also in the parts.
    bytes: usize,
    in_open: usize,
    parts: Vec<Part>,
    spool: Spool,
}

#[derive(Default)]
struct Window {
    lines: Vec<u8>,
    /// Hashes of its events.
    known: HashSet<u64>,
    parts: usize,
}

impl<'a> Windows<'a> {
    fn new(path: &'a str, folder: &'a Path) -> Self {
        Self {
            path,
            folder,
            open: BTreeMap::new(),
            bytes: 0,
            in_open: 0,
            parts: Vec::new(),
            spool: Spool::default(),
        }
    }

    /// Makes parts of what all windows have. The same files always give the same parts.
    fn flush(&mut self) -> Result<()> {
        self.in_open = 0;
        for (name, window) in &mut self.open {
            let lines = Bytes::from(std::mem::take(&mut window.lines));
            if lines.is_empty() {
                continue;
            }
            let address = format!("{}#{name}", self.path);
            self.parts.push(Part {
                name: match window.parts {
                    0 => address,
                    n => format!("part {n} of {address}"),
                },
                window: name.clone(),
                times: Times::of(&lines),
                lines: self.spool.hold(self.folder, lines).map_err(no_file)?,
                stored: None,
            });
            window.parts += 1;
        }
        Ok(())
    }

    fn event(&mut self, name: &str, event: &RawValue) -> Result<()> {
        use std::hash::{BuildHasher as _, BuildHasherDefault, DefaultHasher};
        let hasher = BuildHasherDefault::<DefaultHasher>::default();
        let window = self.open.entry(name.to_owned()).or_default();
        // Files overlap when their writer was started again.
        if !event.get().starts_with('{') || !window.known.insert(hasher.hash_one(event.get())) {
            return Ok(());
        }
        let lines = &mut window.lines;
        let before = lines.len();
        lines.push(b'[');
        lines.extend(serde_json::to_vec(name).unwrap_or_default());
        lines.push(b',');
        // Between values there can be line ends. Inside of a text they are escaped.
        lines.extend(event.get().bytes().map(|byte| match byte {
            b'\n' | b'\r' => b' ',
            byte => byte,
        }));
        lines.extend(b"]\n");
        self.bytes += lines.len() - before;
        self.in_open += lines.len() - before;
        // Within a file: it is in memory too, and one can be a whole recording.
        if self.in_open > PIECE_BYTES {
            self.flush()?;
        }
        Ok(())
    }

    /// A gzip file of the format v1 or LTS. What can be read of a bad one is kept.
    fn add(&mut self, data: Bytes) -> Result<Result<(), (Severity, &'static str)>> {
        #[derive(Deserialize)]
        struct Line<'a> {
            window_id: String,
            #[serde(borrow)]
            data: Vec<&'a RawValue>,
        }
        #[derive(Deserialize)]
        struct Whole<'a> {
            #[serde(borrow)]
            snapshot_data_by_window_id: BTreeMap<String, Vec<&'a RawValue>>,
        }
        // The end of the file says how long it is. A text that grows would need twice as much.
        let length = data.last_chunk().map_or(0, |end| u32::from_le_bytes(*end));
        let mut text = Vec::with_capacity(LARGEST_FILE.min(length as usize + 64));
        let limit = LARGEST_FILE as u64;
        let mut reader = flate2::read::MultiGzDecoder::new(&data[..]).take(limit);
        let mut state = match reader.read_to_end(&mut text) {
            Ok(_) if text.len() < LARGEST_FILE => Ok(()),
            Ok(_) => Err(LARGE_BLOCK),
            Err(_) => Err(BLOCK_DAMAGED),
        };
        drop(reader);
        drop(data);
        if let Ok(whole) = serde_json::from_slice::<Whole<'_>>(&text) {
            for (window, events) in &whole.snapshot_data_by_window_id {
                for event in events {
                    self.event(window, event)?;
                }
            }
            return Ok(state);
        }
        for line in text.split(|byte| *byte == b'\n') {
            if line.trim_ascii().is_empty() {
                continue;
            }
            match serde_json::from_slice::<Line<'_>>(line) {
                Ok(line) => {
                    for event in &line.data {
                        self.event(&line.window_id, event)?;
                    }
                }
                Err(_) => state = state.and(Err(BLOCK_DAMAGED)),
            }
        }
        Ok(state)
    }
}

/// When an object of the format v2 was written: `.../30d/<milliseconds>-<random>`.
fn stored(key: &str) -> Option<i64> {
    let (time, _) = key.rsplit('/').next()?.split_once('-')?;
    time.parse().ok()
}

/// Windows that are not here, but may still come: those that the source has stored only
/// now. With the time of their first event, unless the clock of the client is ahead: then
/// nobody knows from when they are.
fn late(
    parts: &[Part],
    live: Option<&HashMap<String, i64>>,
    recent: std::time::Duration,
) -> HashMap<String, Option<i64>> {
    let now = Utc::now();
    let recent = (now - recent).timestamp_millis();
    let mut windows: HashMap<String, (i64, i64, bool)> = HashMap::new();
    for part in parts {
        if live.is_some_and(|live| live.contains_key(&part.window)) {
            continue;
        }
        let window = windows
            .entry(part.window.clone())
            .or_insert((i64::MAX, i64::MIN, false));
        window.0 = window.0.min(part.times.first);
        window.2 |= part.times.last > part.stored.unwrap_or(now.timestamp_millis());
        if part.stored.is_none() {
            window.1 = window.1.max(part.times.last_until_now);
        }
        window.1 = window.1.max(part.stored.unwrap_or(i64::MIN));
    }
    let late = windows
        .into_iter()
        .filter(|(_, (_, last, _))| *last > recent);
    late.map(|(window, (first, _, is_ahead))| (window, (!is_ahead).then_some(first)))
        .collect()
}

/// The time of an event, if it has one.
fn time_of(line: &[u8]) -> Option<i64> {
    #[derive(Deserialize)]
    struct Event {
        timestamp: serde_json::Number,
    }
    let (_, event): (serde::de::IgnoredAny, Event) = serde_json::from_slice(line).ok()?;
    #[allow(clippy::cast_possible_truncation)]
    event
        .timestamp
        .as_i64()
        .or_else(|| event.timestamp.as_f64().map(|time| time as i64))
}

/// By part: when it begins, or None if it has nothing that is not here already. And
/// whether something is left out for that.
fn firsts(
    session: &Session,
    parts: &[Part],
    live: Option<&HashMap<String, i64>>,
) -> (Vec<Option<i64>>, bool) {
    let mut is_cut = false;
    let firsts = parts.iter().map(|part| {
        let until = live.and_then(|windows| windows.get(&part.window)).copied();
        is_cut |= until.is_some_and(|until| part.times.last >= until);
        part.times.first_before(until, session.start)
    });
    (firsts.collect(), is_cut)
}

impl Session {
    fn figures(&self, event_count: u32) -> Figures {
        let number = |number: i64| u32::try_from(number.max(0)).unwrap_or(u32::MAX);
        Figures {
            event_count,
            click_count: number(self.clicks),
            keypress_count: number(self.keys),
            mouse_activity_count: number(self.mouse),
            console_log_count: number(self.logs),
            console_warn_count: number(self.warnings),
            console_error_count: number(self.errors),
            active_milliseconds: self.active.max(0).unsigned_abs(),
        }
    }
}

impl Part {
    fn block_id(&self) -> Uuid {
        Uuid::new_v5(&Uuid::NAMESPACE_URL, self.name.as_bytes())
    }

    /// Without what happened from `until` on, which was recorded here too.
    fn into_block(
        self,
        team: TeamId,
        session: &Session,
        first: i64,
        until: Option<i64>,
        spool: &mut Spool,
    ) -> Result<OldBlock> {
        let block_id = self.block_id();
        let is_cut = until.is_some_and(|until| self.times.last >= until);
        let mut last = self.times.last;
        let mut lines = spool.read(self.lines).map_err(no_file)?;
        if is_cut {
            last = i64::MIN;
            let mut kept = Vec::new();
            for line in lines.split_inclusive(|byte| *byte == b'\n') {
                let time = time_of(line);
                if until.is_some_and(|until| time.is_some_and(|time| time >= until)) {
                    continue;
                }
                last = last.max(time.unwrap_or(i64::MIN));
                kept.extend(line);
            }
            lines = kept.into();
        }
        let count = lines.split_inclusive(|byte| *byte == b'\n').count();
        let time = |time| DateTime::from_timestamp_millis(time).unwrap_or_default();
        Ok(OldBlock {
            team_id: team,
            session_id: session.id.clone(),
            block_id,
            window_id: self.window,
            distinct_id: session.distinct_id.clone(),
            first_timestamp: time(first),
            last_timestamp: time(last.max(first)),
            figures: Figures {
                event_count: u32::try_from(count).unwrap_or(u32::MAX),
                ..Figures::default()
            },
            first_url: String::new(),
            snapshot_source: if session.source.is_empty() {
                "web".into()
            } else {
                session.source.clone()
            },
            expires_at: DateTime::<Utc>::MAX_UTC,
            lines,
            console_logs: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_whose_clock_is_ahead_does_not_make_an_old_recording_new() {
        let now = Utc::now().timestamp_millis();
        let part = |window: &str, time: i64| {
            let lines = Bytes::from(format!("[\"{window}\",{{\"timestamp\":{time}}}]"));
            Part {
                window: window.into(),
                times: Times::of(&lines),
                lines: Held::Memory(lines),
                stored: Some(now - 1000),
                name: String::new(),
            }
        };
        // The first was recorded a minute ago by a clock that is an hour ahead.
        let parts = [part("ahead", now + 3_540_000), part("right", now - 60_000)];
        let late = late(&parts, None, std::time::Duration::from_secs(900));
        assert_eq!(late.get("ahead"), Some(&None));
        assert_eq!(late.get("right"), Some(&Some(now - 60_000)));
    }
}
