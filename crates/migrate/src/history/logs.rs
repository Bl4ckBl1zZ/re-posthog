//! `migrate copy --logs` and `migrate verify --logs`: logs and spans by environment and day.
//! 8.3 and 8.4 of `docs/compat/migration`.
//!
//! The source has no key for these tables, but gives each row an id. Both sides are
//! compared by minute, with the number and a checksum of the ids. Only minutes that differ
//! are read, and only rows whose id is not here are stored. So a copy can be interrupted
//! and repeated, and brings what has arrived since.
//!
//! Rows that we have sent to the source came back with our marker. They are not copied, but
//! each one must be here.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Duration;

use app_core::ids::TeamId;
use app_logs::import::{self, MIRRORED_BY, MIRRORED_ID, OldLog, OldSpan};
use base64::Engine as _;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use uuid::Uuid;

use super::events::LOST_HERE;
use super::{History, HistoryError, Notes, Result, Tally, copied_table, from_micros};
use crate::check::products::numbered;
use crate::progress::{Finding, Progress as _, Severity, Unit, UnitId};
use crate::report::Section;
use crate::schema::ChTable;
use crate::source::SourceError;

pub const STEP: &str = "copy logs";
pub const VERIFY: &str = "verify logs";
/// One unit per day: `<environment>/<table>/<day>`.
pub const DAYS: &str = "logs";
/// Units of [`DAYS`] too, so that a cutover waits for them.
const PASS: &str = "pass";
const COMPARED: &str = "compared";
const TEAMS: &str = "verify_logs";

/// Rows in one query, if they are not in the same minute.
const PAGE: u64 = 10_000;
/// Smaller parts are read if an answer is larger.
const PAGE_BYTES: u64 = 64 << 20;
/// One row can have a few MB.
const MOST_PARTS: u32 = 1 << 16;
/// For uuids in one query.
const UUIDS: usize = 1000;
const TIMEOUT: Duration = Duration::from_secs(600);
/// Rows are stamped a while before they can be read.
const OVERLAP: chrono::TimeDelta = chrono::TimeDelta::minutes(10);
const MINUTE: i64 = 60;
const DAY: i64 = 86_400;

type Reason = (Severity, &'static str);
const EXPIRED: Reason = (
    Severity::Warning,
    "left out: older than the new project keeps them. To bring them too, set a longer time in \
     the settings of logs there and copy again",
);
const EXPIRING: Reason = (
    Severity::Info,
    "left out: they would be deleted here within a day",
);
const FORWARDED: Reason = (Severity::Info, "left out: we have sent them there");
const DROPPED: Reason = (
    Severity::Warning,
    "we have sent them there, but they are not here. The project has rules that leave out a part, \
     which can be why",
);
const NO_ID: Reason = (
    Severity::Warning,
    "left out: rows without a valid id, which cannot be told apart",
);
const NOT_TEXT: Reason = (
    Severity::Warning,
    "rows with bytes that are not text. They were copied with the character U+FFFD in their place",
);
const NO_TRACE: Reason = (
    Severity::Warning,
    "rows with the id of a trace or a span that cannot be read. They were copied with zeros in \
     its place",
);
const NO_PART: Reason = (
    Severity::Warning,
    "rows with an event or a link that is not a JSON object. They were copied with an empty one \
     in its place",
);
const TWICE: Reason = (
    Severity::Info,
    "rows that the source has twice, with the same id. They are here once",
);
const MISSING: Reason = (Severity::Blocker, "rows of the source that are not here");
const OTHER_CONTENT: Reason = (
    Severity::Blocker,
    "rows with another content than at the source, in a sample of each day",
);
pub const LATE: Reason = (
    Severity::Blocker,
    "rows that have arrived at the source since the last copy. Run `migrate copy --logs` again",
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Logs,
    Spans,
}

impl Kind {
    fn table(self) -> &'static str {
        match self {
            Self::Logs => "logs",
            Self::Spans => "trace_spans",
        }
    }

    fn things(self) -> &'static str {
        match self {
            Self::Logs => "logs",
            Self::Spans => "spans",
        }
    }
}

/// The tables of the source with one kind of rows. While PostHog changes from one table to
/// the next, both can have the same rows.
struct Old<'a> {
    kind: Kind,
    tables: Vec<&'a ChTable>,
    /// Of what we have sent there.
    marker: Option<String>,
    /// Tables that cannot be copied, since a column is missing.
    unusable: Vec<String>,
}

/// Seconds, of whole minutes. The end does not belong to it.
type Span = (i64, i64);

#[derive(Debug, Deserialize)]
struct Minute {
    minute: i64,
    rows: u64,
    checksum: u64,
}

/// One part of the rows of a time: those whose id falls into it.
type Part = (u32, u32);
const ALL: Part = (0, 1);

impl<'a> Old<'a> {
    fn find(history: &'a History<'_>, kind: Kind) -> Self {
        let schema = &history.schema.clickhouse;
        let base = kind.table();
        // PostHog can have its logs in a database of their own.
        let apart = history
            .config
            .posthog_setting("CLICKHOUSE_LOGS_CLUSTER_DATABASE");
        let mut tables: Vec<&ChTable> = Vec::new();
        let named = schema.tables.iter().filter(|table| {
            let name = table.name.strip_suffix("_distributed");
            let name = name.unwrap_or(&table.name);
            (table.database == schema.database || Some(&*table.database) == apart)
                && (name == base || numbered(name, base))
        });
        for table in named {
            let table = if table.stores_rows() {
                Some(table)
            } else {
                schema.data(&table.name)
            };
            let known = |table: &ChTable| tables.iter().any(|known| known.path() == table.path());
            tables.extend(table.filter(|table| table.rows != Some(0) && !known(table)));
        }
        let needed = ["uuid", "team_id", "timestamp"];
        let (tables, unusable): (Vec<&ChTable>, Vec<&ChTable>) = tables
            .into_iter()
            .partition(|table| needed.iter().all(|column| table.has(column)));
        let unusable = unusable.iter().map(|table| schema.label(table)).collect();
        let mirror = history.target.mirror.as_ref();
        let marker = mirror.map(|mirror| mirror.marker.clone());
        Self {
            kind,
            tables,
            marker: marker.filter(|marker| !marker.is_empty()),
            unusable,
        }
    }

    fn note_unusable(&self, notes: &mut Notes) {
        let findings = self.unusable.iter().map(|table| Finding {
            severity: Severity::Blocker,
            entity: self.kind.things().into(),
            item: format!("table {table}"),
            reason: "has not the columns that are needed to copy it".into(),
            count: 1,
            ids: None,
        });
        notes.found.extend(findings);
    }

    /// Rows of all tables. `columns` gives those of one.
    fn rows(&self, columns: impl Fn(&ChTable) -> String) -> String {
        let one = |table: &&ChTable| {
            // The start of the sort key: up to a day before.
            let bucket = table.columns.get("time_bucket");
            let bucket = if bucket.is_some_and(|column| column.kind.starts_with("DateTime")) {
                "AND time_bucket >= toDateTime({from:Int64} - 90000) \
                 AND time_bucket < toDateTime({to:Int64})"
            } else {
                ""
            };
            format!(
                "SELECT {} FROM {} WHERE team_id = {{team:Int64}} {bucket} \
                 AND timestamp >= toDateTime64({{from:Int64}}, 6) \
                 AND timestamp < toDateTime64({{to:Int64}}, 6) \
                 AND cityHash64(toString(uuid)) % {{parts:UInt32}} = {{part:UInt32}}",
                columns(table),
                table.path()
            )
        };
        let all: Vec<String> = self.tables.iter().map(one).collect();
        format!("({})", all.join(" UNION ALL "))
    }

    fn marker_of(table: &ChTable) -> &'static str {
        if table.has("resource_attributes") {
            "resource_attributes[{mark:String}]"
        } else {
            "''"
        }
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        history: &History<'_>,
        sql: &str,
        team: i64,
        (from, to): Span,
        (part, parts): Part,
    ) -> Result<Vec<T>, SourceError> {
        let query = history.source.clickhouse.query(sql);
        let query = query
            .param("team", team)
            .param("from", from)
            .param("to", to)
            .param("part", part)
            .param("parts", parts)
            .param("mark", MIRRORED_BY)
            .param("marker", self.marker.as_deref().unwrap_or_default());
        query.max_bytes(PAGE_BYTES).all().await
    }

    /// Whether we have not sent the row there.
    fn own(&self) -> &'static str {
        if self.marker.is_some() {
            "marker != {marker:String}"
        } else {
            "true"
        }
    }

    /// Of the rows that are to be copied.
    async fn minutes(&self, history: &History<'_>, team: i64, span: Span) -> Result<Vec<Minute>> {
        let rows = self.rows(|table| {
            let marker = if self.marker.is_some() {
                Self::marker_of(table)
            } else {
                "''"
            };
            format!("timestamp, toUUIDOrNull(toString(uuid)) AS id, {marker} AS marker")
        });
        let sql = format!(
            "SELECT toInt64(toUnixTimestamp(toStartOfMinute(timestamp))) AS minute, \
             count() AS rows, sum(cityHash64(assumeNotNull(id))) AS checksum FROM {rows} \
             WHERE id IS NOT NULL AND {} GROUP BY minute ORDER BY minute",
            self.own()
        );
        Ok(self.ask(history, &sql, team, span, ALL).await?)
    }

    /// Ids here of the rows that we have sent there, by minute.
    async fn sent(&self, history: &History<'_>, team: i64, span: Span) -> Result<Vec<Minute>> {
        let sql = format!(
            "SELECT toInt64(toUnixTimestamp(toStartOfMinute(timestamp))) AS minute, \
             count() AS rows, sum(cityHash64(ifNull(ours, toUUID('{}')))) AS checksum FROM {} \
             WHERE marker = {{marker:String}} GROUP BY minute ORDER BY minute",
            Uuid::nil(),
            self.sent_rows()
        );
        Ok(self.ask(history, &sql, team, span, ALL).await?)
    }

    fn sent_rows(&self) -> String {
        self.rows(|table| {
            let ours = if table.has("attributes_map_str") {
                format!("attributes_map_str['{MIRRORED_ID}__str']")
            } else {
                format!("attributes['{MIRRORED_ID}']")
            };
            let marker = Self::marker_of(table);
            format!(
                "timestamp, toUUIDOrNull({ours}) AS ours, toUUIDOrNull(toString(uuid)) AS id, \
                 {marker} AS marker"
            )
        })
    }

    /// Everything of the rows that are to be copied.
    fn whole(&self) -> String {
        let columns = |table: &ChTable| {
            let clean = |column: &str| {
                if table.has(column) {
                    format!("toValidUTF8(toString({column})) AS {column}_")
                } else {
                    format!("'' AS {column}_")
                }
            };
            let number = |column: &str| {
                if table.has(column) {
                    format!("toInt64({column}) AS {column}_")
                } else {
                    format!("toInt64(0) AS {column}_")
                }
            };
            let time = |column: &str| {
                let column_or = if table.has(column) {
                    column
                } else {
                    "timestamp"
                };
                format!("toUnixTimestamp64Micro(toDateTime64({column_or}, 6)) AS {column}_")
            };
            let pairs = |column: &str, name: &str| {
                format!(
                    "CAST(mapApply((k, v) -> (toValidUTF8(toString(k)), toValidUTF8(v)), {column}), \
                     'Map(String, String)') AS {name}"
                )
            };
            let none = |name: &str| format!("CAST(map(), 'Map(String, String)') AS {name}");
            let resource = if table.has("resource_attributes") {
                pairs("resource_attributes", "resource_")
            } else {
                none("resource_")
            };
            let (attributes, has_ending) = if table.has("attributes_map_str") {
                (pairs("attributes_map_str", "attributes_"), true)
            } else if table.has("attributes") {
                (pairs("attributes", "attributes_"), false)
            } else {
                (none("attributes_"), false)
            };
            let mut list = vec![
                "ifNull(toUUIDOrNull(toString(uuid)), toUUID('00000000-0000-0000-0000-000000000000')) AS id"
                    .to_owned(),
                format!("{} AS marker", Self::marker_of(table)),
                format!("toUInt8({}) AS has_ending", u8::from(has_ending)),
                time("timestamp"),
                time("observed_timestamp"),
                resource,
                attributes,
            ];
            let mut texts = vec![
                "trace_id",
                "span_id",
                "service_name",
                "instrumentation_scope",
            ];
            let mut lists = "toUInt8(0)".to_owned();
            match self.kind {
                Kind::Logs => {
                    texts.extend(["body", "severity_text", "event_name"]);
                    list.extend(["trace_flags", "severity_number"].map(number));
                }
                Kind::Spans => {
                    texts.extend(["parent_span_id", "trace_state", "name"]);
                    list.extend(["kind", "flags", "status_code"].map(number));
                    list.push(time("end_time"));
                    for column in ["events", "links"] {
                        list.push(if table.has(column) {
                            lists = format!(
                                "{lists} OR arrayExists(v -> NOT isValidUTF8(v), {column})"
                            );
                            format!("arrayMap(v -> toValidUTF8(v), {column}) AS {column}_")
                        } else {
                            format!("CAST([], 'Array(String)') AS {column}_")
                        });
                    }
                }
            }
            let maps = ["resource_attributes", "attributes_map_str", "attributes"];
            let maps = maps
                .iter()
                .filter(|column| table.has(column))
                .map(|column| {
                    format!(
                        "arrayExists(v -> NOT isValidUTF8(v), mapValues({column})) \
                     OR arrayExists(k -> NOT isValidUTF8(toString(k)), mapKeys({column}))"
                    )
                });
            let broken = texts.iter().filter(|column| table.has(column));
            let broken = broken.map(|column| format!("NOT isValidUTF8(toString({column}))"));
            let broken: Vec<String> = broken.chain(maps).collect();
            list.push(format!(
                "toUInt8({} OR {lists}) AS is_broken",
                broken.join(" OR ")
            ));
            list.extend(texts.into_iter().map(clean));
            list.join(", ")
        };
        format!(
            "SELECT * FROM {} WHERE {} ORDER BY timestamp_, id",
            self.rows(columns),
            self.own()
        )
    }
}

/// One row of the source, as [`Old::whole`] gives it. What a kind does not have is empty.
#[derive(Debug, Deserialize)]
struct Row {
    id: Uuid,
    has_ending: u8,
    is_broken: u8,
    timestamp_: i64,
    observed_timestamp_: i64,
    resource_: BTreeMap<String, String>,
    attributes_: BTreeMap<String, String>,
    trace_id_: String,
    span_id_: String,
    service_name_: String,
    instrumentation_scope_: String,
    #[serde(default)]
    body_: String,
    #[serde(default)]
    severity_text_: String,
    #[serde(default)]
    severity_number_: i64,
    #[serde(default)]
    event_name_: String,
    #[serde(default)]
    trace_flags_: i64,
    #[serde(default)]
    parent_span_id_: String,
    #[serde(default)]
    trace_state_: String,
    #[serde(default)]
    name_: String,
    #[serde(default)]
    kind_: i64,
    #[serde(default)]
    flags_: i64,
    #[serde(default)]
    status_code_: i64,
    #[serde(default)]
    end_time_: i64,
    #[serde(default)]
    events_: Vec<String>,
    #[serde(default)]
    links_: Vec<String>,
}

/// Upper-case hex from Base64, or from hex as other versions may have it. None if it is
/// neither.
fn read_hex(id: &str, bytes: usize) -> Option<String> {
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    if id.len() == bytes * 2 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Some(id.to_ascii_uppercase());
    }
    let decoded = LENIENT.decode(id).unwrap_or_default();
    let is_whole = decoded.len() == bytes;
    is_whole.then(|| decoded.iter().map(|byte| format!("{byte:02X}")).collect())
}

/// Zeros if there is none, or if it cannot be read.
fn hex(id: &str, bytes: usize) -> String {
    read_hex(id, bytes).unwrap_or_else(|| "0".repeat(bytes * 2))
}

/// Values of the attributes of events and links are JSON.
fn plain(attributes: &Value) -> BTreeMap<String, String> {
    let pairs = attributes.as_object().into_iter().flatten();
    let pairs = pairs.map(|(key, value)| {
        let value = match value {
            Value::String(json) => match serde_json::from_str(json) {
                Ok(value) => import::attribute_text(value),
                Err(_) => json.clone(),
            },
            value => import::attribute_text(value.clone()),
        };
        (key.clone(), value)
    });
    pairs.collect()
}

fn event(text: &str) -> Value {
    let event: Value = serde_json::from_str(text).unwrap_or_default();
    let time = event["time_unix_nano"].as_i64().filter(|time| *time != 0);
    let time = time.map(|time| DateTime::from_timestamp_nanos(time).to_rfc3339());
    json!({
        "name": event["name"].as_str().unwrap_or_default(),
        "timestamp": time,
        "attributes": plain(&event["attributes"]),
    })
}

fn link(text: &str) -> Value {
    let link: Value = serde_json::from_str(text).unwrap_or_default();
    let id = |name: &str, bytes| hex(link[name].as_str().unwrap_or_default(), bytes);
    json!({
        "trace_id": id("trace_id", 16),
        "span_id": id("span_id", 8),
        "attributes": plain(&link["attributes"]),
    })
}

impl Row {
    /// What gets lost of it.
    fn losses(&self) -> Vec<Reason> {
        let is_lost = |id: &str, bytes| !id.is_empty() && read_hex(id, bytes).is_none();
        let read = |text: &String| serde_json::from_str::<Value>(text).unwrap_or_default();
        let links: Vec<Value> = self.links_.iter().map(read).collect();
        let is_lost_link = |link: &Value| {
            let id = |name: &str| link[name].as_str().unwrap_or_default();
            is_lost(id("trace_id"), 16) || is_lost(id("span_id"), 8)
        };
        let mut losses = Vec::new();
        if self.is_broken != 0 {
            losses.push(NOT_TEXT);
        }
        if is_lost(&self.trace_id_, 16)
            || is_lost(&self.span_id_, 8)
            || is_lost(&self.parent_span_id_, 8)
            || links.iter().any(is_lost_link)
        {
            losses.push(NO_TRACE);
        }
        let mut events = self.events_.iter().map(read);
        if events.any(|event| !event.is_object()) || links.iter().any(|link| !link.is_object()) {
            losses.push(NO_PART);
        }
        losses
    }

    fn attributes(&mut self) -> BTreeMap<String, String> {
        let attributes = std::mem::take(&mut self.attributes_);
        if self.has_ending == 0 {
            return attributes;
        }
        let pairs = attributes.into_iter().map(|(key, value)| {
            let key = key.strip_suffix("__str").map(str::to_owned).unwrap_or(key);
            (key, value)
        });
        pairs.collect()
    }

    fn into_log(mut self) -> OldLog {
        OldLog {
            uuid: self.id,
            timestamp: from_micros(self.timestamp_),
            observed: from_micros(self.observed_timestamp_),
            trace_id: hex(&self.trace_id_, 16),
            span_id: hex(&self.span_id_, 8),
            trace_flags: u32::try_from(self.trace_flags_).unwrap_or_default(),
            attributes: self.attributes(),
            body: self.body_,
            severity_text: self.severity_text_,
            severity_number: i32::try_from(self.severity_number_).unwrap_or_default(),
            resource_attributes: self.resource_,
            service_name: self.service_name_,
            instrumentation_scope: self.instrumentation_scope_,
            event_name: self.event_name_,
        }
    }

    fn into_span(mut self) -> OldSpan {
        OldSpan {
            uuid: self.id,
            trace_id: hex(&self.trace_id_, 16),
            span_id: hex(&self.span_id_, 8),
            parent_span_id: hex(&self.parent_span_id_, 8),
            attributes: self.attributes(),
            trace_state: self.trace_state_,
            name: self.name_,
            kind: i32::try_from(self.kind_).unwrap_or_default(),
            flags: u32::try_from(self.flags_).unwrap_or_default(),
            timestamp: from_micros(self.timestamp_),
            end_time: from_micros(self.end_time_),
            observed: from_micros(self.observed_timestamp_),
            resource_attributes: self.resource_,
            service_name: self.service_name_,
            instrumentation_scope: self.instrumentation_scope_,
            status_code: i32::try_from(self.status_code_).unwrap_or_default(),
            events: self.events_.iter().map(|text| event(text)).collect(),
            links: self.links_.iter().map(|text| link(text)).collect(),
        }
    }
}

/// One environment on both sides.
#[derive(Clone, Copy)]
struct Pair {
    there: i64,
    here: TeamId,
}

/// Rows here, copied or not.
async fn minutes_here(
    history: &History<'_>,
    kind: Kind,
    team: TeamId,
    (from, to): Span,
    is_copy: bool,
) -> Result<HashMap<i64, (u64, u64)>> {
    let sql = format!(
        "SELECT toInt64(toUnixTimestamp(toStartOfMinute(timestamp))) AS minute, count() AS rows, \
         sum(cityHash64(uuid)) AS checksum FROM {} WHERE team_id = {{team:Int64}} \
         AND timestamp >= toDateTime64({{from:Int64}}, 6) \
         AND timestamp < toDateTime64({{to:Int64}}, 6) \
         AND is_copy = {{copy:Bool}} GROUP BY minute",
        kind.table()
    );
    let rows = history.clickhouse.statement(sql).timeout(TIMEOUT);
    let rows: Vec<Minute> = rows
        .param("team", team)
        .param("from", from)
        .param("to", to)
        .param("copy", is_copy)
        .rows()
        .await?;
    let rows = rows.into_iter();
    Ok(rows
        .map(|row| (row.minute, (row.rows, row.checksum)))
        .collect())
}

/// Which of these are here. Without a time it looks everywhere.
async fn ids_here(
    history: &History<'_>,
    kind: Kind,
    team: TeamId,
    span: Option<Span>,
    is_copy: bool,
    ids: &[Uuid],
) -> Result<HashSet<Uuid>> {
    #[derive(Deserialize)]
    struct Found {
        uuid: Uuid,
    }
    let time = if span.is_some() {
        "AND timestamp >= toDateTime64({from:Int64}, 6) AND timestamp < toDateTime64({to:Int64}, 6)"
    } else {
        ""
    };
    let sql = format!(
        "SELECT DISTINCT uuid FROM {} WHERE team_id = {{team:Int64}} {time} \
         AND is_copy = {{copy:Bool}} AND uuid IN {{uuids:Array(UUID)}}",
        kind.table()
    );
    let mut found = HashSet::new();
    for ids in ids.chunks(UUIDS) {
        let mut rows = history.clickhouse.statement(sql.clone()).timeout(TIMEOUT);
        if let Some((from, to)) = span {
            rows = rows.param("from", from).param("to", to);
        }
        let rows = rows
            .param("team", team)
            .param("copy", is_copy)
            .param_array("uuids", ids.iter().map(Uuid::to_string));
        found.extend(rows.rows::<Found>().await?.into_iter().map(|row| row.uuid));
    }
    Ok(found)
}

/// Minutes together that have about a page of rows.
fn pages(minutes: impl IntoIterator<Item = Minute>) -> Vec<Span> {
    let mut pages: Vec<(Span, u64)> = Vec::new();
    for minute in minutes {
        let end = minute.minute + MINUTE;
        match pages.last_mut() {
            // Only neighbours: what lies between was found to be the same.
            Some((span, rows)) if span.1 == minute.minute && *rows + minute.rows <= PAGE => {
                span.1 = end;
                *rows += minute.rows;
            }
            _ => pages.push(((minute.minute, end), minute.rows)),
        }
    }
    pages.into_iter().map(|(span, _)| span).collect()
}

/// What to read next, smaller after an answer was too large.
struct Work(Vec<(Span, Part)>);

impl Work {
    fn new(pages: Vec<Span>) -> Self {
        Self(pages.into_iter().rev().map(|span| (span, ALL)).collect())
    }

    fn split(&mut self, (from, to): Span, (part, parts): Part, error: SourceError) -> Result<()> {
        if !error.is_limit() || parts >= MOST_PARTS {
            return Err(error.into());
        }
        if to - from > MINUTE {
            let middle = from + (to - from) / MINUTE / 2 * MINUTE;
            self.0.push(((middle, to), ALL));
            self.0.push(((from, middle), ALL));
        } else {
            self.0.push(((from, to), (part + parts, parts * 2)));
            self.0.push(((from, to), (part, parts * 2)));
        }
        Ok(())
    }
}

/// A day of an environment at the source.
#[derive(Debug, Deserialize)]
struct Day {
    team: i64,
    day: NaiveDate,
    rows: i64,
}

fn span(day: NaiveDate) -> Span {
    let start = day.and_time(chrono::NaiveTime::MIN).and_utc().timestamp();
    (start, start + DAY)
}

async fn days(history: &History<'_>, old: &Old<'_>) -> Result<BTreeMap<i64, Vec<Day>>> {
    let tables = old.tables.iter().map(|table| {
        format!(
            "SELECT toInt64(team_id) AS team, toDate(timestamp, 'UTC') AS day FROM {}",
            table.path()
        )
    });
    let sql = format!(
        "SELECT team, day, toInt64(count()) AS rows FROM ({}) GROUP BY team, day ORDER BY team, day",
        tables.collect::<Vec<_>>().join(" UNION ALL ")
    );
    let mut teams: BTreeMap<i64, Vec<Day>> = BTreeMap::new();
    if old.tables.is_empty() {
        return Ok(teams);
    }
    for day in history.source.clickhouse.query(sql).all::<Day>().await? {
        teams.entry(day.team).or_default().push(day);
    }
    Ok(teams)
}

/// The first day that is copied. Rows of the days before are deleted here within a day, or
/// would be at once.
async fn first_day(history: &History<'_>, kind: Kind, team: TeamId) -> Result<(u32, NaiveDate)> {
    let (logs, spans) = import::retention(&history.postgres, team).await?;
    let days = match kind {
        Kind::Logs => logs,
        Kind::Spans => spans,
    };
    let first = Utc::now().date_naive() - chrono::Days::new(u64::from(days.saturating_sub(1)));
    Ok((days, first))
}

/// Saves days that are too old, and returns the others.
async fn leave_out(
    history: &History<'_>,
    old: &Old<'_>,
    there: i64,
    days: Vec<Day>,
    first: NaiveDate,
) -> Result<Vec<Day>> {
    let (days, gone): (Vec<_>, Vec<_>) = days.into_iter().partition(|day| day.day >= first);
    let mut tally = Tally::default();
    for day in &gone {
        let is_last = day.day.succ_opt() == Some(first);
        let reason = if is_last { EXPIRING } else { EXPIRED };
        tally.add_many(reason, day.day, day.rows);
    }
    let count = gone.iter().map(|day| day.rows).sum();
    let unit = Unit {
        read: count,
        skipped: count,
        completed_at: Some(Utc::now()),
        ..Unit::default()
    };
    let findings = tally.findings(old.kind.things(), &format!("environment {there}"));
    let id = UnitId::new(DAYS, format!("{there}/{}/older", old.kind.table()));
    history.progress.save(&id, &unit, STEP, &findings).await?;
    Ok(days)
}

/// Marks where a run is: when it began, and whether it is done.
async fn save_pass(history: &History<'_>, name: &str, step: &str, is_done: bool) -> Result<()> {
    let unit = Unit {
        cursor: Some(json!({ "started": Utc::now() })),
        completed_at: is_done.then(Utc::now),
        ..Unit::default()
    };
    let id = UnitId::new(DAYS, name);
    Ok(history.progress.save(&id, &unit, step, &[]).await?)
}

/// Ends the parts that this run has not come to, and drops what was found about them.
async fn close_old(
    history: &History<'_>,
    entity: &str,
    step: &str,
    started: DateTime<Utc>,
    is_part: impl Fn(&str) -> bool,
) -> Result<()> {
    for (name, unit) in history.progress.units(entity).await? {
        if is_part(&name) && unit.completed_at.is_none_or(|time| time < started) {
            let unit = Unit {
                completed_at: Some(Utc::now()),
                ..unit
            };
            let id = UnitId::new(entity, name);
            history.progress.save(&id, &unit, step, &[]).await?;
        }
    }
    Ok(())
}

pub async fn copy(history: &History<'_>) -> Result<Section> {
    app_core::migration::open(&history.postgres).await?;
    let mut notes = Notes::default();
    let started = Utc::now();
    // Rows have the time of its clock.
    let began = super::source_time(history.source).await?;
    let pass = |is_done: bool| Unit {
        cursor: Some(json!({ "started": began })),
        completed_at: is_done.then(Utc::now),
        ..Unit::default()
    };
    let id = UnitId::new(DAYS, PASS);
    history.progress.save(&id, &pass(false), STEP, &[]).await?;
    save_pass(history, COMPARED, STEP, false).await?;
    let waited = import::wait_for_inserts(&history.clickhouse).await;
    waited.map_err(not_stored)?;
    for kind in [Kind::Logs, Kind::Spans] {
        let old = Old::find(history, kind);
        old.note_unusable(&mut notes);
        for (there, days) in days(history, &old).await? {
            let count = days.iter().map(|day| day.rows).sum();
            let Some(here) = history.team(there, kind.things(), count, &mut notes) else {
                continue;
            };
            let (keep, first) = first_day(history, kind, here).await?;
            let days = leave_out(history, &old, there, days, first).await?;
            let team = Pair { there, here };
            for day in days {
                copy_day(history, &old, team, day.day, keep).await?;
            }
        }
    }
    // Days that the source no longer has, also from a run that was interrupted.
    close_old(history, DAYS, STEP, started, |name| name.contains('/')).await?;
    history.save_notes("logs_notes", STEP, &notes).await?;
    history.progress.save(&id, &pass(true), STEP, &[]).await?;
    history.say("now run `migrate verify --logs`");
    let mut section = Section::new("logs", "Logs and spans");
    let units = history.progress.units(DAYS).await?;
    for kind in [Kind::Logs, Kind::Spans] {
        let own = units.iter().filter(|(name, _)| {
            name.split('/').nth(1) == Some(kind.table()) && !name.ends_with("/older")
        });
        let own = own
            .map(|(name, unit)| (name.clone(), unit.clone()))
            .collect();
        copied_table(&mut section, &own, &format!("Copied {}", kind.things()));
    }
    Ok(section)
}

async fn copy_day(
    history: &History<'_>,
    old: &Old<'_>,
    team: Pair,
    day: NaiveDate,
    keep: u32,
) -> Result<()> {
    let kind = old.kind;
    let id = UnitId::new(DAYS, format!("{}/{}/{day}", team.there, kind.table()));
    let mut unit = Unit::default();
    // Not done until all of it is.
    history.progress.save(&id, &unit, STEP, &[]).await?;
    let mut tally = Tally::default();
    let whole = old.whole();
    let there = old.minutes(history, team.there, span(day)).await?;
    let here = minutes_here(history, kind, team.here, span(day), true).await?;
    let (same, differ): (Vec<_>, Vec<_>) = there
        .into_iter()
        .partition(|minute| here.get(&minute.minute) == Some(&(minute.rows, minute.checksum)));
    for minute in same {
        let rows = i64::try_from(minute.rows).unwrap_or(i64::MAX);
        unit.read += rows;
        unit.written += rows;
    }
    let mut stored = 0;
    let mut work = Work::new(pages(differ));
    while let Some((span, part)) = work.0.pop() {
        let page = old
            .ask::<Row>(history, &whole, team.there, span, part)
            .await;
        let mut rows = match page {
            Ok(rows) => rows,
            Err(error) => {
                work.split(span, part, error)?;
                continue;
            }
        };
        rows.retain(|row| !row.id.is_nil());
        let all = rows.len();
        let mut seen = HashSet::new();
        rows.retain(|row| {
            let is_new = seen.insert(row.id);
            if !is_new {
                tally.add(TWICE, row.id);
            }
            is_new
        });
        for row in &rows {
            for reason in row.losses() {
                tally.add(reason, row.id);
            }
        }
        unit.read += rows_of(all);
        unit.written += rows_of(rows.len());
        unit.skipped += rows_of(all - rows.len());
        let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
        let known = ids_here(history, kind, team.here, Some(span), true, &ids).await?;
        rows.retain(|row| !known.contains(&row.id));
        if rows.is_empty() {
            continue;
        }
        stored += rows.len();
        let (mut logs, mut spans) = (Vec::new(), Vec::new());
        for row in rows {
            match kind {
                Kind::Logs => logs.push(row.into_log()),
                Kind::Spans => spans.push(row.into_span()),
            }
        }
        let done = import::insert(&history.clickhouse, team.here, keep, logs, spans).await;
        done.map_err(not_stored)?;
    }
    let sent = check_sent(history, old, team, day, &mut tally).await?;
    let nameless = nameless(history, old, team, day).await?;
    if nameless > 0 {
        tally.add_many(NO_ID, day, nameless);
    }
    unit.read += sent + nameless;
    unit.skipped += sent + nameless;
    unit.completed_at = Some(Utc::now());
    let findings = tally.findings(kind.things(), &format!("environment {}", team.there));
    history.progress.save(&id, &unit, STEP, &findings).await?;
    if stored > 0 {
        let things = kind.things();
        history.say(&format!(
            "environment {}, {day}: {stored} {things}",
            team.there
        ));
    }
    Ok(())
}

fn rows_of(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// Without what the server says: that can hold data.
fn not_stored(error: anyhow::Error) -> HistoryError {
    match error.downcast::<app_core::clickhouse::Error>() {
        Ok(error) => error.into(),
        Err(_) => HistoryError::Other("logs could not be stored at the target".into()),
    }
}

/// Rows without a valid id.
async fn nameless(history: &History<'_>, old: &Old<'_>, team: Pair, day: NaiveDate) -> Result<i64> {
    #[derive(Deserialize)]
    struct Count {
        rows: i64,
    }
    let marker = |table: &ChTable| {
        format!(
            "toUUIDOrNull(toString(uuid)) AS id, {} AS marker",
            if old.marker.is_some() {
                Old::marker_of(table)
            } else {
                "''"
            }
        )
    };
    let sql = format!(
        "SELECT toInt64(count()) AS rows FROM {} WHERE id IS NULL AND {}",
        old.rows(marker),
        old.own()
    );
    let rows: Vec<Count> = old.ask(history, &sql, team.there, span(day), ALL).await?;
    Ok(rows.first().map_or(0, |row| row.rows))
}

/// Looks if the rows that we have sent there are here. Returns how many there are.
async fn check_sent(
    history: &History<'_>,
    old: &Old<'_>,
    team: Pair,
    day: NaiveDate,
    tally: &mut Tally,
) -> Result<i64> {
    #[derive(Deserialize)]
    struct Sent {
        id: Option<Uuid>,
        ours: Option<Uuid>,
    }
    if old.marker.is_none() {
        return Ok(0);
    }
    let there = old.sent(history, team.there, span(day)).await?;
    let count = there.iter().map(|minute| minute.rows).sum::<u64>();
    if count == 0 {
        return Ok(0);
    }
    let kind = old.kind;
    let count = i64::try_from(count).unwrap_or(i64::MAX);
    let here = minutes_here(history, kind, team.here, span(day), false).await?;
    let differ = there
        .into_iter()
        .filter(|minute| here.get(&minute.minute) != Some(&(minute.rows, minute.checksum)));
    let sql = format!(
        "SELECT id, ours FROM {} WHERE marker = {{marker:String}} ORDER BY timestamp, id",
        old.sent_rows()
    );
    let has_rules: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM logs_sampling_rules WHERE team_id = $1 AND enabled)",
    )
    .bind(team.here)
    .fetch_one(&history.postgres)
    .await?;
    let mut lost = 0;
    let mut work = Work::new(pages(differ));
    while let Some((span, part)) = work.0.pop() {
        let rows: Vec<Sent> = match old.ask(history, &sql, team.there, span, part).await {
            Ok(rows) => rows,
            Err(error) => {
                work.split(span, part, error)?;
                continue;
            }
        };
        let ids: Vec<Uuid> = rows.iter().filter_map(|row| row.ours).collect();
        let near = ids_here(history, kind, team.here, Some(span), false, &ids).await?;
        // The source changes times that are far off.
        let rest: Vec<Uuid> = ids.into_iter().filter(|id| !near.contains(id)).collect();
        let far = ids_here(history, kind, team.here, None, false, &rest).await?;
        for row in rows {
            let is_here = row
                .ours
                .is_some_and(|id| near.contains(&id) || far.contains(&id));
            if !is_here {
                lost += 1;
                let reason = if has_rules { DROPPED } else { LOST_HERE };
                tally.add(reason, row.id.unwrap_or_default());
            }
        }
    }
    if count > lost {
        tally.add_many(FORWARDED, day, count - lost);
    }
    Ok(count)
}

#[derive(Deserialize)]
struct Service {
    service: String,
    rows: u64,
    checksum: u64,
}

/// What was found for a service on one day.
#[derive(Default, Clone, Copy)]
struct Look {
    there: u64,
    here: u64,
    twice: u64,
    missing: u64,
}

pub async fn verify(history: &History<'_>) -> Result<Section> {
    let started = Utc::now();
    let pass = history.progress.unit(&UnitId::new(DAYS, PASS)).await?;
    let Some(pass) = pass else {
        let text = "nothing was copied yet: run `migrate copy --logs` first";
        return Err(HistoryError::Other(text.into()));
    };
    if pass.completed_at.is_none() {
        let text = "the copy is not finished: run `migrate copy --logs` again";
        return Err(HistoryError::Other(text.into()));
    }
    let began = pass
        .cursor
        .and_then(|cursor| cursor["started"].as_str()?.parse().ok());
    let began: DateTime<Utc> = began.unwrap_or_default();
    let mut section = Section::new("logs", "Logs and spans");
    let mut notes = Notes::default();
    let (mut totals, mut all) = (Vec::new(), Vec::new());
    let mut contents = Vec::new();
    for kind in [Kind::Logs, Kind::Spans] {
        let old = Old::find(history, kind);
        old.note_unusable(&mut notes);
        for (there, days) in days(history, &old).await? {
            let count = days.iter().map(|day| day.rows).sum();
            let Some(here) = history.team(there, kind.things(), count, &mut notes) else {
                continue;
            };
            let (_, first) = first_day(history, kind, here).await?;
            let (days, gone): (Vec<_>, Vec<_>) = days.into_iter().partition(|day| day.day >= first);
            let gone: i64 = gone.iter().map(|day| day.rows).sum();
            let team = Pair { there, here };
            let mut tally = Tally::default();
            let (mut sum, mut sent, mut nameless_rows) = (Look::default(), 0, 0);
            let mut sample = Sample::default();
            for day in &days {
                let services = compare(history, &old, team, day.day, began, &mut tally).await?;
                sent += check_sent(history, &old, team, day.day, &mut tally).await?;
                nameless_rows += nameless(history, &old, team, day.day).await?;
                sample
                    .day(history, &old, team, day.day, started, &mut tally)
                    .await?;
                for (service, look) in services {
                    sum.there += look.there;
                    sum.missing += look.missing;
                    sum.twice += look.twice;
                    all.push(vec![
                        json!(there),
                        json!(kind.things()),
                        json!(day.day),
                        json!(service),
                        json!(look.there),
                        json!(look.here),
                        json!(look.missing),
                    ]);
                }
            }
            let left_out = gone + sent + nameless_rows;
            let left_out = left_out + i64::try_from(sum.twice).unwrap_or(i64::MAX);
            totals.push(vec![
                json!(there),
                json!(kind.things()),
                json!(days.len()),
                json!(sum.there),
                json!(left_out),
                json!(sum.missing),
            ]);
            let unit = Unit {
                read: i64::try_from(sum.there).unwrap_or(i64::MAX),
                completed_at: Some(Utc::now()),
                ..Unit::default()
            };
            let findings = tally.findings(kind.things(), &format!("environment {there}"));
            let id = UnitId::new(TEAMS, format!("{there}/{}", kind.table()));
            history.progress.save(&id, &unit, VERIFY, &findings).await?;
            let fields = sample.fields.iter();
            let fields: Vec<String> = fields.map(|(name, n)| format!("{name} ({n})")).collect();
            contents.push(vec![
                json!(there),
                json!(kind.things()),
                json!(sample.compared),
                json!(sample.different),
                json!(fields.join(", ")),
            ]);
            let result = if sum.missing > 0 || sample.different > 0 {
                "differs"
            } else {
                "fits"
            };
            let (count, things) = (sum.there, kind.things());
            history.say(&format!("environment {there}: {count} {things}, {result}"));
        }
    }
    close_old(history, TEAMS, VERIFY, started, |_| true).await?;
    history
        .save_notes("verify_logs_notes", VERIFY, &notes)
        .await?;
    save_pass(history, COMPARED, VERIFY, true).await?;
    let columns = [
        "environment",
        "what",
        "days",
        "to copy at the source",
        "left out on purpose",
        "missing here",
    ];
    section.whole_table("Compared", &columns, totals);
    let columns = [
        "environment",
        "what",
        "day",
        "service",
        "at the source",
        "copied here",
        "missing here",
    ];
    // What differs first, since a table in a report has an end.
    all.sort_by_key(|row| row[6] == json!(0));
    section.table("By service and day", &columns, all);
    let columns = [
        "environment",
        "what",
        "compared",
        "different",
        "fields that differ",
    ];
    section.whole_table("Contents, by a sample of each day", &columns, contents);
    Ok(section)
}

/// Rows of both sides, field by field. A checksum over everything would make the source read
/// all of it once more, as the copy has done.
#[derive(Default)]
struct Sample {
    compared: usize,
    different: usize,
    /// How many rows differ in it.
    fields: BTreeMap<&'static str, usize>,
}

impl Sample {
    /// About a thousand rows: some of several minutes, others at the next run.
    async fn day(
        &mut self,
        history: &History<'_>,
        old: &Old<'_>,
        team: Pair,
        day: NaiveDate,
        started: DateTime<Utc>,
        tally: &mut Tally,
    ) -> Result<()> {
        const ROWS: u64 = 1000;
        const MINUTES: u64 = 10;
        let minutes = old.minutes(history, team.there, span(day)).await?;
        let mut work = Work::new(Vec::new());
        if minutes.iter().map(|minute| minute.rows).sum::<u64>() <= ROWS {
            work.0.push((span(day), ALL));
        } else {
            let step = (minutes.len() as u64).div_ceil(MINUTES).max(1);
            let first = started.timestamp().unsigned_abs() % step;
            let chosen = minutes.iter().skip(first as usize).step_by(step as usize);
            work.0.extend(chosen.map(|minute| {
                let parts = minute.rows.div_ceil(ROWS / MINUTES).min(MOST_PARTS.into());
                let span = (minute.minute, minute.minute + MINUTE);
                (span, (0, u32::try_from(parts).unwrap_or(1)))
            }));
        }
        let whole = old.whole();
        while let Some((span, part)) = work.0.pop() {
            let there: Vec<Row> = match old.ask(history, &whole, team.there, span, part).await {
                Ok(rows) => rows,
                Err(error) => {
                    work.split(span, part, error)?;
                    continue;
                }
            };
            let ids: Vec<Uuid> = there.iter().map(|row| row.id).collect();
            let here = rows_here(history, old.kind, team.here, span, &ids).await?;
            for row in there {
                // One that is missing is found elsewhere.
                let Some(here) = here.get(&row.id) else {
                    continue;
                };
                self.compared += 1;
                let differ = differences(&row, here);
                if !differ.is_empty() {
                    self.different += 1;
                    tally.add(OTHER_CONTENT, row.id);
                }
                for field in differ {
                    *self.fields.entry(field).or_default() += 1;
                }
            }
        }
        Ok(())
    }
}

/// Copied rows in the form of those of the source.
async fn rows_here(
    history: &History<'_>,
    kind: Kind,
    team: TeamId,
    (from, to): Span,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, Row>> {
    let own = match kind {
        Kind::Logs => {
            "body AS body_, toString(severity_text) AS severity_text_, \
             toInt64(severity_number) AS severity_number_, event_name AS event_name_, \
             toInt64(trace_flags) AS trace_flags_"
        }
        Kind::Spans => {
            "parent_span_id AS parent_span_id_, trace_state AS trace_state_, \
             toString(name) AS name_, toInt64(kind) AS kind_, toInt64(flags) AS flags_, \
             toInt64(status_code) AS status_code_, \
             toUnixTimestamp64Micro(end_time) AS end_time_, \
             JSONExtractArrayRaw(events) AS events_, JSONExtractArrayRaw(links) AS links_"
        }
    };
    let sql = format!(
        "SELECT uuid AS id, toUInt8(0) AS has_ending, toUInt8(0) AS is_broken, \
         toUnixTimestamp64Micro(timestamp) AS timestamp_, \
         toUnixTimestamp64Micro(observed_timestamp) AS observed_timestamp_, \
         resource_attributes AS resource_, attributes AS attributes_, trace_id AS trace_id_, \
         span_id AS span_id_, toString(service_name) AS service_name_, \
         instrumentation_scope AS instrumentation_scope_, {own} FROM {} \
         WHERE team_id = {{team:Int64}} AND timestamp >= toDateTime64({{from:Int64}}, 6) \
         AND timestamp < toDateTime64({{to:Int64}}, 6) AND is_copy \
         AND uuid IN {{uuids:Array(UUID)}}",
        kind.table()
    );
    let mut found = HashMap::new();
    for ids in ids.chunks(UUIDS) {
        let rows = history.clickhouse.statement(sql.clone()).timeout(TIMEOUT);
        let rows = rows
            .param("team", team)
            .param("from", from)
            .param("to", to)
            .param_array("uuids", ids.iter().map(Uuid::to_string));
        found.extend(
            rows.rows::<Row>()
                .await?
                .into_iter()
                .map(|row| (row.id, row)),
        );
    }
    Ok(found)
}

/// Names of the fields that are not the same. It does not use what the copy uses to change a
/// row, or a mistake there would be on both sides. What is meant to differ:
/// - ids are Base64 at the source and hex here,
/// - a name of an attribute can have an ending there that says its type,
/// - the attributes of events and links are JSON there, and a number can be written shorter here,
/// - a span ends here at its start if it ended before that.
fn differences(there: &Row, here: &Row) -> Vec<&'static str> {
    let mut differ = Vec::new();
    let mut same = |name: &'static str, is_same: bool| {
        if !is_same {
            differ.push(name);
        }
    };
    same("timestamp", there.timestamp_ == here.timestamp_);
    let observed = there.observed_timestamp_ == here.observed_timestamp_;
    same("observed_timestamp", observed);
    let end = there.end_time_.max(there.timestamp_.min(here.end_time_));
    same("end_time", end == here.end_time_);
    for (name, there, here) in [
        ("trace_id", &there.trace_id_, &here.trace_id_),
        ("span_id", &there.span_id_, &here.span_id_),
        (
            "parent_span_id",
            &there.parent_span_id_,
            &here.parent_span_id_,
        ),
    ] {
        same(name, is_id(there, here));
    }
    for (name, there, here) in [
        ("body", &there.body_, &here.body_),
        ("severity_text", &there.severity_text_, &here.severity_text_),
        ("service_name", &there.service_name_, &here.service_name_),
        (
            "instrumentation_scope",
            &there.instrumentation_scope_,
            &here.instrumentation_scope_,
        ),
        ("event_name", &there.event_name_, &here.event_name_),
        ("trace_state", &there.trace_state_, &here.trace_state_),
        ("name", &there.name_, &here.name_),
    ] {
        same(name, there == here);
    }
    for (name, there, here) in [
        (
            "severity_number",
            there.severity_number_,
            here.severity_number_,
        ),
        ("trace_flags", there.trace_flags_, here.trace_flags_),
        ("kind", there.kind_, here.kind_),
        ("flags", there.flags_, here.flags_),
        ("status_code", there.status_code_, here.status_code_),
    ] {
        same(name, there == here);
    }
    same("resource_attributes", there.resource_ == here.resource_);
    let ending = if there.has_ending == 1 { "__str" } else { "" };
    let names = there.attributes_.iter();
    let attributes = names.map(|(name, value)| (name.strip_suffix(ending).unwrap_or(name), value));
    let attributes: BTreeMap<&str, &String> = attributes.collect();
    let stored = here.attributes_.iter();
    let stored: BTreeMap<&str, &String> =
        stored.map(|(name, value)| (name.as_str(), value)).collect();
    same("attributes", attributes == stored);
    for (name, there, here) in [
        ("events", &there.events_, &here.events_),
        ("links", &there.links_, &here.links_),
    ] {
        let pairs = there.iter().zip(here);
        let is_same = there.len() == here.len() && { pairs }.all(|(a, b)| is_part(a, b));
        same(name, is_same);
    }
    differ
}

/// Whether the hex here is the id there.
fn is_id(there: &str, here: &str) -> bool {
    if there.eq_ignore_ascii_case(here) {
        return true;
    }
    let bytes: Option<Vec<u8>> = (0..here.len() / 2)
        .map(|n| u8::from_str_radix(here.get(n * 2..n * 2 + 2)?, 16).ok())
        .collect();
    let bytes = bytes.unwrap_or_default();
    // One that is missing or cannot be read is zeros here.
    let is_readable = there.trim_end_matches('=').len() == (bytes.len() * 4).div_ceil(3);
    if there.is_empty() || !is_readable {
        return bytes.iter().all(|byte| *byte == 0);
    }
    let encoded = base64::engine::general_purpose::STANDARD_NO_PAD.encode(&bytes);
    encoded == there.trim_end_matches('=')
}

/// Whether an event or a link is the same.
fn is_part(there: &str, here: &str) -> bool {
    let read = |text: &str| serde_json::from_str::<Value>(text).unwrap_or_default();
    let (there, here) = (read(there), read(here));
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let time = there["time_unix_nano"].as_i64().unwrap_or_default();
    let stored = here["timestamp"].as_str().unwrap_or_default();
    let stored = DateTime::parse_from_rfc3339(stored).ok();
    let stored = stored.and_then(|time| time.timestamp_nanos_opt());
    let empty = serde_json::Map::new();
    let of = |value: &Value| value["attributes"].as_object().unwrap_or(&empty).clone();
    let (old, new) = (of(&there), of(&here));
    text(&there["name"]) == text(&here["name"])
        && time == stored.unwrap_or_default()
        && ["trace_id", "span_id"]
            .iter()
            .all(|name| here[name].is_null() || is_id(&text(&there[name]), &text(&here[name])))
        && old.len() == new.len()
        && old
            .iter()
            .all(|(name, value)| new.get(name).is_some_and(|new| is_value(value, new)))
}

/// An attribute of an event is JSON in a text there, and the plain text of it here.
fn is_value(there: &Value, here: &Value) -> bool {
    let Some(here) = here.as_str() else {
        return false;
    };
    let there = match there {
        Value::String(json) => match serde_json::from_str(json) {
            Ok(value) => value,
            Err(_) => return json == here,
        },
        value => value.clone(),
    };
    match there {
        Value::String(text) => text == here,
        Value::Null => here.is_empty(),
        Value::Number(number) => {
            number.to_string() == here || number.as_f64() == here.parse::<f64>().ok()
        }
        value => serde_json::from_str::<Value>(here).is_ok_and(|here| here == value),
    }
}

/// Both sides by service.
async fn compare(
    history: &History<'_>,
    old: &Old<'_>,
    team: Pair,
    day: NaiveDate,
    began: DateTime<Utc>,
    tally: &mut Tally,
) -> Result<BTreeMap<String, Look>> {
    let kind = old.kind;
    let rows = old.rows(|table| {
        let marker = if old.marker.is_some() {
            Old::marker_of(table)
        } else {
            "''"
        };
        let or = |column: &str, instead: &str| {
            if table.has(column) { column } else { instead }.to_owned()
        };
        format!(
            "timestamp, toUUIDOrNull(toString(uuid)) AS id, {marker} AS marker, \
             toValidUTF8(toString({})) AS service, {} AS arrived",
            or("service_name", "''"),
            or("observed_timestamp", "timestamp")
        )
    });
    let sql = format!(
        "SELECT service, count() AS rows, sum(cityHash64(assumeNotNull(id))) AS checksum \
         FROM {rows} WHERE id IS NOT NULL AND {} GROUP BY service",
        old.own()
    );
    let there: Vec<Service> = old.ask(history, &sql, team.there, span(day), ALL).await?;
    let sql = format!(
        "SELECT toString(service_name) AS service, count() AS rows, \
         sum(cityHash64(uuid)) AS checksum FROM {} WHERE team_id = {{team:Int64}} \
         AND timestamp >= toDateTime64({{from:Int64}}, 6) \
         AND timestamp < toDateTime64({{to:Int64}}, 6) AND is_copy GROUP BY service",
        kind.table()
    );
    let (from, to) = span(day);
    let here = history.clickhouse.statement(sql).timeout(TIMEOUT);
    let here = here
        .param("team", team.here)
        .param("from", from)
        .param("to", to);
    let here: Vec<Service> = here.rows().await?;
    let here: BTreeMap<String, (u64, u64)> = here
        .into_iter()
        .map(|row| (row.service, (row.rows, row.checksum)))
        .collect();
    let mut found: BTreeMap<String, Look> = BTreeMap::new();
    let mut differ = BTreeSet::new();
    for row in there {
        let (rows, checksum) = here.get(&row.service).copied().unwrap_or_default();
        if (rows, checksum) != (row.rows, row.checksum) {
            differ.insert(row.service.clone());
        }
        let look = found.entry(row.service).or_default();
        look.there = row.rows;
        look.here = rows;
    }
    if differ.is_empty() {
        return Ok(found);
    }
    #[derive(Deserialize)]
    struct Key {
        // Another name than in the condition, which would mean this one.
        key: Uuid,
        service: String,
        arrived: i64,
    }
    let sql = format!(
        "SELECT assumeNotNull(id) AS key, service, \
         toUnixTimestamp64Micro(toDateTime64(arrived, 6)) AS arrived \
         FROM {rows} WHERE id IS NOT NULL AND {} ORDER BY timestamp, id",
        old.own()
    );
    let minutes = old.minutes(history, team.there, span(day)).await?;
    let stored = minutes_here(history, kind, team.here, span(day), true).await?;
    let minutes = minutes
        .into_iter()
        .filter(|minute| stored.get(&minute.minute) != Some(&(minute.rows, minute.checksum)));
    let mut work = Work::new(pages(minutes));
    while let Some((span, part)) = work.0.pop() {
        let rows: Vec<Key> = match old.ask(history, &sql, team.there, span, part).await {
            Ok(rows) => rows,
            Err(error) => {
                work.split(span, part, error)?;
                continue;
            }
        };
        let ids: Vec<Uuid> = rows.iter().map(|row| row.key).collect();
        let known = ids_here(history, kind, team.here, Some(span), true, &ids).await?;
        let mut seen = HashSet::new();
        for row in rows {
            let look = found.entry(row.service).or_default();
            if !seen.insert(row.key) {
                look.twice += 1;
            } else if !known.contains(&row.key) {
                look.missing += 1;
                let is_late = from_micros(row.arrived) >= began - OVERLAP;
                tally.add(if is_late { LATE } else { MISSING }, row.key);
            }
        }
    }
    Ok(found)
}

/// Logs or spans at the source, of which nothing was copied yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    /// `logs` or `spans`.
    pub what: &'static str,
    /// Also those that we have sent there.
    pub rows: i64,
    pub days: usize,
    /// Rows that a copy leaves out, since the new project does not keep them so long.
    pub too_old: i64,
    /// What stops a copy.
    pub blockers: Vec<String>,
}

/// What `copy` would have to do. It is empty once a copy has begun: then its units say it.
pub async fn left(history: &History<'_>) -> Result<Vec<Left>> {
    let mut found = Vec::new();
    if !history.progress.units(DAYS).await?.is_empty() {
        return Ok(found);
    }
    for kind in [Kind::Logs, Kind::Spans] {
        let old = Old::find(history, kind);
        let mut notes = Notes::default();
        old.note_unusable(&mut notes);
        let mut left = Left {
            what: kind.things(),
            rows: 0,
            days: 0,
            too_old: 0,
            blockers: Vec::new(),
        };
        let mut all = BTreeSet::new();
        for (there, days) in days(history, &old).await? {
            let count = days.iter().map(|day| day.rows).sum();
            let Some(here) = history.team(there, kind.things(), count, &mut notes) else {
                continue;
            };
            let (_, first) = first_day(history, kind, here).await?;
            for day in days {
                if day.day >= first {
                    left.rows += day.rows;
                    all.insert(day.day);
                } else if day.day.succ_opt() != Some(first) {
                    left.too_old += day.rows;
                }
            }
        }
        left.days = all.len();
        let blockers = notes.found.into_iter();
        let blockers = blockers.filter(|found| found.severity == Severity::Blocker);
        left.blockers = blockers
            .map(|found| format!("{} [{}] {}", found.entity, found.item, found.reason))
            .collect();
        if left.rows > 0 || left.too_old > 0 || !left.blockers.is_empty() {
            found.push(left);
        }
    }
    Ok(found)
}

/// Logs or spans of one environment that came here directly and are not at the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stay {
    /// Its id here.
    pub team: i64,
    /// `logs` or `spans`.
    pub what: &'static str,
    pub rows: u64,
    pub first: DateTime<Utc>,
    pub last: DateTime<Utc>,
}

/// For the way back: what the mirror did not bring to the source. `teams` are the
/// environments here, each with its id there.
pub async fn only_here(
    history: &History<'_>,
    teams: &BTreeMap<i64, Option<i64>>,
) -> Result<Vec<Stay>> {
    let mut found = Vec::new();
    for kind in [Kind::Logs, Kind::Spans] {
        let old = Old::find(history, kind);
        for (&here, &there) in teams {
            let there = there.filter(|_| old.marker.is_some() && !old.tables.is_empty());
            found.extend(stay(history, &old, TeamId(here), there).await?);
        }
    }
    found.sort_by_key(|stay| (stay.team, stay.what));
    Ok(found)
}

async fn stay(
    history: &History<'_>,
    old: &Old<'_>,
    here: TeamId,
    there: Option<i64>,
) -> Result<Option<Stay>> {
    #[derive(Deserialize)]
    struct Here {
        day: NaiveDate,
        first: i64,
        last: i64,
    }
    /// Of one pass. The ids of more would need much memory.
    const MOST: u64 = 2_000_000;
    let kind = old.kind;
    let sql = format!(
        "SELECT toDate(timestamp, 'UTC') AS day, toUnixTimestamp64Micro(min(timestamp)) AS first, \
         toUnixTimestamp64Micro(max(timestamp)) AS last FROM {} \
         WHERE team_id = {{team:Int64}} AND NOT is_copy GROUP BY day ORDER BY day",
        kind.table()
    );
    let rows = history.clickhouse.statement(sql).param("team", here);
    let days: Vec<Here> = rows.timeout(TIMEOUT).rows().await?;
    let (Some(start), Some(end)) = (days.first(), days.last()) else {
        return Ok(None);
    };
    let (first, last) = (start.first, end.last);
    // The source can have them under the time at which they came there, which is later.
    let end = end.day.max(Utc::now().date_naive()) + chrono::Days::new(1);
    let (mut ours, mut theirs) = (Vec::new(), Vec::new());
    for day in start.day.iter_days().take_while(|day| *day <= end) {
        let mut here = minutes_here(history, kind, here, span(day), false).await?;
        let there = match there {
            Some(there) => old.sent(history, there, span(day)).await?,
            None => Vec::new(),
        };
        for minute in there {
            if here.get(&minute.minute) == Some(&(minute.rows, minute.checksum)) {
                here.remove(&minute.minute);
            } else {
                theirs.push(minute);
            }
        }
        let here = here.into_iter().map(|(minute, (rows, checksum))| Minute {
            minute,
            rows,
            checksum,
        });
        ours.extend(here);
    }
    ours.sort_by_key(|minute| minute.minute);
    let count: u64 = ours.iter().map(|minute| minute.rows).sum();
    let mut stay = Stay {
        team: here.0,
        what: kind.things(),
        rows: count,
        first: from_micros(first),
        last: from_micros(last),
    };
    let Some(there) = there.filter(|_| !theirs.is_empty()) else {
        // Nothing to compare with, so all of these minutes are only here.
        if let (Some(first), Some(last)) = (ours.first(), ours.last()) {
            let time = |minute: i64| DateTime::from_timestamp(minute, 0).unwrap_or_default();
            stay.first = stay.first.max(time(first.minute));
            stay.last = stay.last.min(time(last.minute + MINUTE));
        }
        return Ok(Some(stay).filter(|stay| stay.rows > 0));
    };
    let (ours, theirs) = (pages(ours), pages(theirs));
    let passes = u32::try_from(count.div_ceil(MOST)).unwrap_or(u32::MAX);
    let mut times: Option<(i64, i64)> = None;
    stay.rows = 0;
    for pass in 0..passes {
        let missing = missing(
            history,
            old,
            (here, there),
            (&ours, &theirs),
            (pass, passes),
        );
        for time in missing.await?.into_values() {
            stay.rows += 1;
            let (first, last) = times.unwrap_or((time, time));
            times = Some((first.min(time), last.max(time)));
        }
    }
    let Some((first, last)) = times else {
        return Ok(None);
    };
    (stay.first, stay.last) = (from_micros(first), from_micros(last));
    Ok(Some(stay))
}

/// Ids and times of the rows of these minutes here that are not in those minutes there.
async fn missing(
    history: &History<'_>,
    old: &Old<'_>,
    (here, there): (TeamId, i64),
    (ours, theirs): (&[Span], &[Span]),
    (pass, passes): Part,
) -> Result<HashMap<Uuid, i64>> {
    #[derive(Deserialize)]
    struct Found {
        uuid: Uuid,
        at: i64,
    }
    #[derive(Deserialize)]
    struct Sent {
        ours: Uuid,
    }
    let sql = format!(
        "SELECT uuid, toUnixTimestamp64Micro(timestamp) AS at FROM {} \
         WHERE team_id = {{team:Int64}} AND timestamp >= toDateTime64({{from:Int64}}, 6) \
         AND timestamp < toDateTime64({{to:Int64}}, 6) AND NOT is_copy \
         AND cityHash64(uuid) % {{passes:UInt32}} = {{pass:UInt32}}",
        old.kind.table()
    );
    let mut found = HashMap::new();
    for (from, to) in ours {
        let rows = history.clickhouse.statement(sql.clone()).timeout(TIMEOUT);
        let rows = rows
            .param("team", here)
            .param("from", *from)
            .param("to", *to);
        let rows = rows.param("passes", passes).param("pass", pass);
        let rows = rows.rows::<Found>().await?.into_iter();
        found.extend(rows.map(|row| (row.uuid, row.at)));
    }
    let sql = format!(
        "SELECT assumeNotNull(ours) AS ours FROM {} WHERE marker = {{marker:String}} \
         AND ours IS NOT NULL AND cityHash64(assumeNotNull(ours)) % {passes} = {pass}",
        old.sent_rows()
    );
    let mut work = Work::new(theirs.to_vec());
    while let Some((span, part)) = work.0.pop() {
        match old.ask::<Sent>(history, &sql, there, span, part).await {
            Ok(rows) => rows.iter().for_each(|row| {
                found.remove(&row.ours);
            }),
            Err(error) => work.split(span, part, error)?,
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_become_hex() {
        assert_eq!(hex("AQIDBAUGBwg=", 8), "0102030405060708");
        assert_eq!(hex("AQIDBAUGBwg", 8), "0102030405060708");
        assert_eq!(hex("00ff00ff00ff00ff", 8), "00FF00FF00FF00FF");
        assert_eq!(hex("", 8), "0000000000000000");
        assert_eq!(hex("***", 16), "0".repeat(32));
    }

    #[test]
    fn the_same_content_is_known_in_both_forms() {
        for (there, here, is_same) in [
            ("AQIDBAUGBwg=", "0102030405060708", true),
            ("AQIDBAUGBwg", "0102030405060708", true),
            ("AQIDBAUGBwg=", "0102030405060709", false),
            ("", "0000000000000000", true),
            ("AAAAAAAAAAA=", "0000000000000000", true),
            ("AQIDBAUGBwg=", "0000000000000000", false),
            ("00ff00ff00ff00ff", "00FF00FF00FF00FF", true),
        ] {
            assert_eq!(is_id(there, here), is_same, "{there} {here}");
        }
        for (there, here, is_same) in [
            (json!("440.0"), "440", true),
            (json!("\"440.0\""), "440.0", true),
            (json!("\"440.0\""), "440", false),
            (json!("441"), "440", false),
            (json!("{\"a\":1}"), "{\"a\":1}", true),
            (json!("true"), "true", true),
            (json!("x y"), "x z", false),
        ] {
            assert_eq!(is_value(&there, &json!(here)), is_same, "{there} {here}");
        }
    }

    #[test]
    fn pages_hold_neighbours_only() {
        let minute = |minute: i64, rows| Minute {
            minute: minute * MINUTE,
            rows,
            checksum: 0,
        };
        let list = [
            minute(1, 10),
            minute(2, 10),
            minute(4, 10),
            minute(5, PAGE),
            minute(6, 1),
        ];
        assert_eq!(pages(list), [(60, 180), (240, 300), (300, 360), (360, 420)]);
    }

    #[test]
    fn large_answers_are_split() {
        let large = || SourceError::TooLarge {
            server: String::new(),
        };
        let mut work = Work::new(Vec::new());
        work.split((0, 180), ALL, large()).unwrap();
        assert_eq!(work.0, [((60, 180), ALL), ((0, 60), ALL)]);
        let (span, part) = work.0.pop().unwrap();
        work.split(span, part, large()).unwrap();
        let (span, part) = work.0.pop().unwrap();
        assert_eq!((span, part), ((0, 60), (0, 2)));
        work.split(span, part, large()).unwrap();
        let parts: Vec<Part> = work.0.iter().map(|work| work.1).collect();
        assert_eq!(parts, [(0, 1), (1, 2), (2, 4), (0, 4)]);
        assert!(work.split(span, (0, MOST_PARTS), large()).is_err());
    }

    /// A new span has the same text for the same value.
    #[test]
    fn attributes_of_events_are_as_new_ones() {
        let old = json!({"a": "440.0", "b": "\"440.0\"", "c": "1.5", "d": 440.0, "e": "x y"});
        let new = plain(&old);
        let values: Vec<_> = new.values().map(String::as_str).collect();
        assert_eq!(values, ["440", "440.0", "1.5", "440", "x y"]);
    }
}
