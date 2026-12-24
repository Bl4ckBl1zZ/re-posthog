//! Texts of AI events: prompts, answers, tools and states. The source cuts them out of the
//! events and keeps them in `ai_events` for 30 days if not set otherwise. Here they belong
//! to the event. 8.2 of `docs/compat/migration`.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use app_core::ids::TeamId;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures::{StreamExt as _, stream};
use serde::Deserialize;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use super::events::SourceEvent;
use super::{History, Result, Tally};
use crate::progress::Severity;
use crate::schema::ChTable;
use crate::source::SourceError;

/// Property and column.
const TEXTS: [(&str, &str); 6] = [
    ("$ai_input", "input"),
    ("$ai_output", "output"),
    ("$ai_output_choices", "output_choices"),
    ("$ai_input_state", "input_state"),
    ("$ai_output_state", "output_state"),
    ("$ai_tools", "tools"),
];
/// Raw JSON of each property. `None`: the event does not have it.
type Texts = [Option<String>; 6];

/// Events in one query, fewer if their texts are long.
pub const AT_ONCE: usize = 500;
const ANSWER_BYTES: u64 = 64 << 20;
/// One event can have 48 MB, and more once it is written as JSON.
const EVENT_BYTES: u64 = 256 << 20;
/// Events in one query to our own ClickHouse.
const OURS_AT_ONCE: usize = 50;
/// The same, fewer if they are large: here they have their files.
const OUR_BYTES: u64 = 64 << 20;
/// Files in memory: a conversation has the same picture in each of its events.
const FILE_BYTES: usize = 64 << 20;
const FILES_AT_ONCE: usize = 8;
/// Of one event with its files. The source takes far less in one event.
const LONGEST: usize = 128 << 20;
/// Room for the ids of traces in one query, see [`super::cost`].
const TRACES: usize = 20_000;
const TIMEOUT: Duration = Duration::from_secs(600);
/// Of one day.
const MOST_EVENTS: u64 = 20_000_000;

type Reason = (Severity, &'static str);
const EXPIRED: Reason = (
    Severity::Warning,
    "AI events whose texts have expired at the source, which keeps them for 30 days unless set \
     otherwise. They were copied without prompts and answers",
);
const NO_FILE: Reason = (
    Severity::Warning,
    "AI events with pictures or other files that are in none of the stores. Their texts were \
     copied with the address of the file in its place",
);
/// The day is copied again by the next run.
pub const UNREAD: Reason = (
    Severity::Blocker,
    "AI events with pictures or other files that could not be read, since a store did not \
     answer. Run the same command again",
);
const TOO_LONG: Reason = (
    Severity::Warning,
    "AI events that would have more than 128 MB with their pictures or other files. Their texts \
     were copied with the address of the file in its place",
);
/// The day is copied again by the next run.
pub const ASIDE: Reason = (
    Severity::Blocker,
    "AI events larger than MIGRATE_LARGEST_AI_EVENT_MB with their texts and files, or that the \
     source could not give within its limits. They were put aside and are not here: the output of \
     the command names each one. Set a higher value (up to 128) or none, give the command enough \
     memory, and run it again before the source forgets their texts: it keeps them for 30 days \
     unless set otherwise",
);
const DIFFER: Reason = (
    Severity::Blocker,
    "AI events whose prompts, answers or files are not here as they are at the source",
);
const ALONE: Reason = (
    Severity::Warning,
    "AI events of which the source has only the texts, and no event. They were not copied, since \
     the events may have been deleted",
);

const POINTER: &str = "phaiblob:";

/// What is missing after [`Source::fill`].
type Lacks = Vec<(Reason, Uuid)>;

/// What [`Source::fill`] has done.
pub struct Filled {
    /// So many events.
    pub done: usize,
    pub lacks: Lacks,
    /// Those of them that must not be stored now.
    pub aside: Vec<Uuid>,
}

pub struct Source<'a> {
    history: &'a History<'a>,
    table: Option<&'a ChTable>,
    /// Time of the oldest texts by environment, in microseconds.
    oldest: HashMap<i64, i64>,
    bucket: String,
    prefix: String,
    files: Mutex<Files>,
    /// Of one event with its files.
    longest: usize,
    /// Whether longer ones wait for a later copy. Else they come without their files.
    puts_aside: bool,
}

/// Files in base64, by environment and hash.
#[derive(Default)]
struct Files {
    known: HashMap<(i64, String), Option<std::sync::Arc<str>>>,
    bytes: usize,
}

/// A file that was moved out of a text:
/// `phaiblob://v1/sha256/<hash>?mime=<type>&size=<bytes>`.
#[derive(Debug, Clone, PartialEq)]
struct Pointer {
    hash: String,
    mime: String,
}

impl Pointer {
    fn parse(text: &str) -> Option<Self> {
        let url = reqwest::Url::parse(text).ok()?;
        let hash = url.path().strip_prefix("/sha256/")?;
        let is_hash = hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit());
        let mime = url.query_pairs().find(|(name, _)| name == "mime")?.1;
        let is_known = url.scheme() == "phaiblob" && url.host_str() == Some("v1") && is_hash;
        is_known.then(|| Self {
            hash: hash.to_owned(),
            mime: mime.into_owned(),
        })
    }
}

/// The parts of raw JSON between the pointers: text, the string with the pointer without
/// its quotes, text, ...
fn split(raw: &str) -> Vec<Result<&str, (&str, Pointer)>> {
    let mut parts = Vec::new();
    let (mut start, mut from) = (0, 0);
    while let Some(at) = raw[from..].find(&format!("\"{POINTER}")) {
        let begin = from + at + 1;
        let Some(length) = raw[begin..].find('"') else {
            break;
        };
        let end = begin + length;
        if let Some(pointer) = Pointer::parse(&raw[begin..end].replace("\\/", "/")) {
            parts.push(Ok(&raw[start..begin]));
            parts.push(Err((&raw[begin..end], pointer)));
            start = end;
        }
        from = end;
    }
    parts.push(Ok(&raw[start..]));
    parts
}

/// Hashes of the files whose type stands next to them, so that the text had only the
/// base64. Elsewhere it had a `data:` address. Nothing if the text is not JSON.
///
/// Never as a tree of values: with many small ones that is a hundred times the text.
fn bare(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut json = serde_json::Deserializer::from_str(text);
    let all = Bare {
        parent: "",
        found: &mut found,
    };
    if all.deserialize(&mut json).is_err() || json.end().is_err() {
        return BTreeSet::new();
    }
    found
}

/// Looks through one value.
struct Bare<'a> {
    /// The name that the value has, or the list that it is in.
    parent: &'a str,
    found: &'a mut BTreeSet<String>,
}

/// What an object has to know about its values.
enum Seen {
    Other,
    Text {
        is_base64: bool,
        file: Option<Pointer>,
    },
}

impl<'de> DeserializeSeed<'de> for Bare<'_> {
    type Value = Seen;

    fn deserialize<D: Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> std::result::Result<Seen, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Bare<'_> {
    type Value = Seen;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a value")
    }

    fn visit_bool<E>(self, _: bool) -> std::result::Result<Seen, E> {
        Ok(Seen::Other)
    }

    fn visit_i64<E>(self, _: i64) -> std::result::Result<Seen, E> {
        Ok(Seen::Other)
    }

    fn visit_u64<E>(self, _: u64) -> std::result::Result<Seen, E> {
        Ok(Seen::Other)
    }

    fn visit_f64<E>(self, _: f64) -> std::result::Result<Seen, E> {
        Ok(Seen::Other)
    }

    fn visit_unit<E>(self) -> std::result::Result<Seen, E> {
        Ok(Seen::Other)
    }

    fn visit_str<E>(self, text: &str) -> std::result::Result<Seen, E> {
        Ok(Seen::Text {
            is_base64: text == "base64",
            file: text
                .starts_with(POINTER)
                .then(|| Pointer::parse(text))
                .flatten(),
        })
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> std::result::Result<Seen, A::Error> {
        let Self { parent, found } = self;
        while items
            .next_element_seed(Bare {
                parent,
                found: &mut *found,
            })?
            .is_some()
        {}
        Ok(Seen::Other)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Seen, A::Error> {
        let Self { parent, found } = self;
        let (mut is_base64, mut has_media, mut has_mime, mut has_format) =
            (false, false, false, false);
        let mut data = None;
        while let Some(name) = map.next_key::<String>()? {
            let seen = map.next_value_seed(Bare {
                parent: &name,
                found: &mut *found,
            })?;
            let is_text = matches!(seen, Seen::Text { .. });
            match name.as_str() {
                "type" => {
                    is_base64 = matches!(
                        seen,
                        Seen::Text {
                            is_base64: true,
                            ..
                        }
                    );
                }
                "media_type" => has_media = is_text,
                "mimeType" | "mime_type" => has_mime |= is_text,
                "format" => has_format = is_text,
                "data" => {
                    data = match seen {
                        Seen::Text { file, .. } => file,
                        Seen::Other => None,
                    };
                }
                _ => {}
            }
        }
        let has_type = is_base64 && has_media || has_mime || parent == "input_audio" && has_format;
        if let Some(pointer) = data.filter(|_| has_type) {
            found.insert(pointer.hash);
        }
        Ok(Seen::Other)
    }
}

/// The texts in the properties of an event.
fn texts(properties: &str) -> Option<Texts> {
    let has = |(name, _): &(&str, &str)| properties.contains(name);
    if !TEXTS.iter().any(has) {
        return None;
    }
    let map: HashMap<Cow<'_, str>, &RawValue> = serde_json::from_str(properties).ok()?;
    let texts = TEXTS.map(|(name, _)| map.get(name).map(|raw| raw.get().to_owned()));
    texts.iter().any(Option::is_some).then_some(texts)
}

/// Adds the texts at the end. All else stays as it is, byte by byte.
fn add(properties: &mut String, texts: &Texts) {
    let end = properties.trim_end().len();
    let Some(inner) = properties[..end]
        .strip_suffix('}')
        .and_then(|rest| rest.trim_start().strip_prefix('{'))
    else {
        return;
    };
    let mut is_empty = inner.trim().is_empty();
    properties.truncate(end - 1);
    for ((name, _), text) in TEXTS.iter().zip(texts) {
        let Some(text) = text else { continue };
        if !is_empty {
            properties.push(',');
        }
        is_empty = false;
        properties.push_str(&format!("\"{name}\":"));
        if serde_json::from_str::<IgnoredAny>(text).is_ok() {
            properties.push_str(text);
        } else {
            properties.push_str(&serde_json::json!(text).to_string());
        }
    }
    properties.push('}');
}

fn length(texts: &Texts) -> usize {
    texts.iter().flatten().map(String::len).sum()
}

fn has_pointer(texts: &Texts) -> bool {
    texts.iter().flatten().any(|text| text.contains(POINTER))
}

/// Selects the texts as an array, also from versions without one of them.
fn columns(table: &ChTable) -> String {
    let columns = TEXTS.map(|(_, column)| {
        if table.has(column) {
            format!("toValidUTF8({column})")
        } else {
            "CAST(NULL AS Nullable(String))".into()
        }
    });
    format!("[{}]", columns.join(", "))
}

/// Properties that ClickHouse does not have to read as JSON: that needs more than ten times
/// their size, and with an event of 25 MB more than a query may use.
const LARGE: &str = "(length(properties) > 1048576)";

/// A checksum of the properties of an AI event without the texts, in an order of its own, as
/// SQL. Of large ones it is one of all of the text. So these seem to differ if their texts were
/// added here, and [`changed`] looks at them.
pub fn hash_without_texts() -> String {
    let names = TEXTS.map(|(name, _)| format!("'{name}'")).join(", ");
    format!(
        "if({LARGE}, cityHash64(properties), cityHash64(toString(arraySort(arrayFilter(\
         x -> x.1 NOT IN ({names}), \
         JSONExtractKeysAndValuesRaw(if({LARGE}, '', properties)))))))"
    )
}

pub fn is_ai(event: &str) -> bool {
    event.starts_with("$ai_")
}

impl<'a> Source<'a> {
    pub async fn new(history: &'a History<'a>) -> Result<Self> {
        #[derive(Deserialize)]
        struct Row {
            team: i64,
            oldest: i64,
        }
        let table = history.schema.clickhouse.data("ai_events");
        let mut oldest = HashMap::new();
        if let Some(table) = table {
            let sql = format!(
                "SELECT team_id AS team, \
                 toUnixTimestamp64Micro(toDateTime64(min(timestamp), 6, 'UTC')) AS oldest \
                 FROM {} GROUP BY team",
                table.path()
            );
            let rows: Vec<Row> = history.source.clickhouse.query(sql).all().await?;
            oldest = rows.iter().map(|row| (row.team, row.oldest)).collect();
        }
        let setting = |name: &str, default: &str| {
            let value = history.config.posthog_setting(name);
            value.unwrap_or(default).to_owned()
        };
        let largest = history.config.limits.largest_ai_event;
        Ok(Self {
            history,
            table,
            oldest,
            bucket: setting("AI_BLOB_S3_BUCKET", "ai-blobs"),
            prefix: setting("AI_BLOB_S3_PREFIX", "aio/"),
            files: Mutex::default(),
            longest: largest.map_or(LONGEST, |largest| largest.min(LONGEST)),
            puts_aside: largest.is_some(),
        })
    }

    /// Whether an event may have texts that are not in its properties.
    pub fn is_split(&self, event: &SourceEvent) -> bool {
        self.table.is_some() && is_ai(&event.event) && texts(&event.properties).is_none()
    }

    /// Puts the texts into the next events, and says how many events are done. Their
    /// texts fit into memory. `size` is the number to try, and is adapted.
    pub async fn fill(
        &self,
        (team, here): (i64, TeamId),
        day: &str,
        events: &mut [SourceEvent],
        size: &mut usize,
    ) -> Result<Filled> {
        let (count, mut found) = loop {
            let count = events.len().min((*size).max(1));
            let limit = if count == 1 && self.puts_aside {
                // JSON in JSON can be twice as long. What is longer is put aside unread.
                (2 * self.longest as u64 + (1 << 20)).min(EVENT_BYTES)
            } else if count == 1 {
                EVENT_BYTES
            } else {
                ANSWER_BYTES
            };
            match self.read(team, &events[..count], limit).await {
                Err(super::HistoryError::Source(error)) if error.is_limit() && count > 1 => {
                    *size = (count / 4).max(1);
                }
                // Not even this one alone.
                Err(super::HistoryError::Source(error))
                    if error.is_limit() && self.puts_aside && count == 1 =>
                {
                    let aside = vec![events[0].uuid];
                    return Ok(Filled {
                        done: 1,
                        lacks: vec![(ASIDE, events[0].uuid)],
                        aside,
                    });
                }
                result => break (count, result?),
            }
        };
        let read = found.values().flatten().flatten().map(String::len);
        if (read.sum::<usize>() as u64) < ANSWER_BYTES / 4 {
            *size = (*size * 2).min(AT_ONCE);
        }
        let mut lacks = Vec::new();
        let mut aside: Vec<(usize, Uuid)> = Vec::new();
        // Files can make the texts much longer, so stop when there is enough.
        let (mut done, mut bytes) = (0, 0);
        for (at, event) in events[..count].iter().enumerate() {
            if bytes as u64 > ANSWER_BYTES {
                *size = done;
                break;
            }
            done += 1;
            let Some(texts) = found.get_mut(&event.uuid) else {
                lacks.push((at, EXPIRED, event.uuid));
                continue;
            };
            let own = event.properties.len();
            let (mut reason, mut is_long) = (None, false);
            if own + length(texts) <= self.longest || !self.puts_aside {
                if has_pointer(texts) {
                    (reason, is_long) = self.put_files(team, texts).await?;
                }
            } else {
                is_long = true;
            }
            if self.puts_aside && (is_long || own + length(texts) > self.longest) {
                aside.push((at, event.uuid));
                found.remove(&event.uuid);
                continue;
            }
            if let Some(reason) = reason {
                lacks.push((at, reason, event.uuid));
            }
            bytes += length(texts);
        }
        // An earlier copy may have what is gone by now, and has it with the files. Events
        // without room for that are left for the next call.
        let mut ids: Vec<Uuid> = lacks.iter().map(|(.., uuid)| *uuid).collect();
        let mut sizes = our_sizes(self.history, here, day, &ids).await?;
        let fit = that_fit(&ids, &sizes, OUR_BYTES);
        if let Some((at, ..)) = lacks.get(fit) {
            done = *at;
            *size = done;
            lacks.truncate(fit);
            ids.truncate(fit);
            sizes.retain(|(id, _)| ids.contains(id));
        }
        let kept = self.kept(here, day, &sizes).await?;
        lacks.retain(|(.., uuid)| !kept.contains_key(uuid));
        found.extend(kept);
        for event in &mut events[..done] {
            if let Some(texts) = found.get(&event.uuid) {
                add(&mut event.properties, texts);
            }
        }
        let aside = aside.into_iter().filter(|(at, _)| *at < done);
        let aside: Vec<Uuid> = aside.map(|(_, uuid)| uuid).collect();
        let lacks = lacks.into_iter().map(|(_, reason, uuid)| (reason, uuid));
        let lacks = lacks.chain(aside.iter().map(|uuid| (ASIDE, *uuid)));
        Ok(Filled {
            done,
            lacks: lacks.collect(),
            aside,
        })
    }

    async fn read(
        &self,
        team: i64,
        events: &[SourceEvent],
        limit: u64,
    ) -> Result<HashMap<Uuid, Texts>> {
        let oldest = self.oldest.get(&team).copied().unwrap_or(i64::MAX);
        let events: Vec<&SourceEvent> = events
            .iter()
            .filter(|event| event.timestamp >= oldest)
            .collect();
        // The table is in the order of the traces.
        let mut found = self.query(team, &events, true, limit).await?;
        let rest: Vec<&SourceEvent> = events
            .into_iter()
            .filter(|event| !found.contains_key(&event.uuid))
            .collect();
        found.extend(self.query(team, &rest, false, limit).await?);
        Ok(found)
    }

    async fn query(
        &self,
        team: i64,
        events: &[&SourceEvent],
        by_trace: bool,
        limit: u64,
    ) -> Result<HashMap<Uuid, Texts>> {
        #[derive(Deserialize)]
        struct Row {
            id: Uuid,
            version: i64,
            texts: Texts,
        }
        #[derive(Deserialize)]
        struct Trace<'a> {
            #[serde(rename = "$ai_trace_id", borrow, default)]
            id: Option<&'a RawValue>,
        }
        let times = events.iter().map(|event| event.timestamp);
        let (Some(table), Some(from), Some(until)) = (self.table, times.clone().min(), times.max())
        else {
            return Ok(HashMap::new());
        };
        let only = if by_trace {
            "AND trace_id IN {traces:Array(String)}"
        } else {
            ""
        };
        let sql = format!(
            "SELECT uuid AS id, toInt64(toUnixTimestamp(_timestamp)) AS version, {} AS texts \
             FROM {} WHERE team_id = {{team:Int64}} {only} AND uuid IN {{uuids:Array(UUID)}} \
             AND timestamp >= fromUnixTimestamp64Micro({{from:Int64}}, 'UTC') \
             AND timestamp <= fromUnixTimestamp64Micro({{until:Int64}}, 'UTC')",
            columns(table),
            table.path()
        );
        let mut events = events.to_vec();
        let mut traces = BTreeSet::new();
        if by_trace {
            // Anybody can send long ids. Those without room are looked for without them.
            let mut room = TRACES;
            events.retain(|event| {
                let trace = serde_json::from_str::<Trace<'_>>(&event.properties).ok();
                let trace = trace.and_then(|trace| trace.id);
                let trace = trace.and_then(|raw| serde_json::from_str::<String>(raw.get()).ok());
                let trace = trace.unwrap_or_default();
                if !traces.contains(&trace) {
                    let Some(rest) = room.checked_sub(super::cost(&trace)) else {
                        return false;
                    };
                    room = rest;
                    traces.insert(trace);
                }
                true
            });
        }
        let mut query = self.history.source.clickhouse.query(sql);
        query = query
            .param("team", team)
            .param("from", from)
            .param("until", until)
            .param_array("uuids", events.iter().map(|event| event.uuid.to_string()))
            // Rows are large.
            .setting("max_block_size", 256)
            .max_bytes(limit);
        if by_trace {
            query = query.param_array("traces", traces);
        }
        let mut newest: HashMap<Uuid, (i64, Texts)> = HashMap::new();
        for row in query.all::<Row>().await? {
            let is_older = newest
                .get(&row.id)
                .is_some_and(|(version, _)| *version >= row.version);
            if !is_older {
                newest.insert(row.id, (row.version, row.texts));
            }
        }
        let newest = newest.into_iter();
        Ok(newest.map(|(id, (_, texts))| (id, texts)).collect())
    }

    /// Texts of events that were copied before.
    async fn kept(
        &self,
        here: TeamId,
        day: &str,
        sizes: &[(Uuid, u64)],
    ) -> Result<HashMap<Uuid, Texts>> {
        let mut found = HashMap::new();
        for part in by_size(sizes, OUR_BYTES) {
            for (id, properties) in ours(self.history, here, day, &part).await? {
                if let Some(texts) = texts(&properties).filter(|texts| !has_pointer(texts)) {
                    found.insert(id, texts);
                }
            }
        }
        Ok(found)
    }

    /// Puts the files back into the texts, as the event had them. Also says whether one was
    /// left out for its length, whatever else is missing.
    async fn put_files(&self, team: i64, texts: &mut Texts) -> Result<(Option<Reason>, bool)> {
        let mut is_long = false;
        let mut problem = None;
        // The same file can stand in a text any number of times.
        let mut size = length(texts);
        for text in texts.iter_mut().flatten() {
            let parts = split(text);
            let hashes: BTreeSet<&str> = parts
                .iter()
                .filter_map(|part| Some(part.as_ref().err()?.1.hash.as_str()))
                .collect();
            if hashes.is_empty() {
                continue;
            }
            let mut files: HashMap<&str, Result<std::sync::Arc<str>, Reason>> = HashMap::new();
            let mut reads = stream::iter(&hashes)
                .map(|hash| async move { (*hash, self.file(team, hash).await) })
                .buffered(FILES_AT_ONCE);
            let mut held = 0;
            while let Some((hash, file)) = reads.next().await {
                let file = file?;
                held += file.as_ref().map_or(0, |file| file.len());
                files.insert(hash, file);
                if held > self.longest {
                    break;
                }
            }
            drop(reads);
            for hash in &hashes {
                files.entry(hash).or_insert(Err(TOO_LONG));
            }
            let (whole, is_cut) = with_files(
                text,
                &parts,
                &files,
                (&mut size, self.longest),
                &mut problem,
            );
            is_long |= is_cut;
            *text = whole;
        }
        Ok((problem, is_long))
    }

    /// One file in base64.
    async fn file(
        &self,
        team: i64,
        hash: &str,
    ) -> Result<std::result::Result<std::sync::Arc<str>, Reason>> {
        let id = (team, hash.to_owned());
        let known = self.files().known.get(&id).cloned();
        if let Some(known) = known {
            return Ok(known.ok_or(NO_FILE));
        }
        let key = format!("{}{team}/sha256/{hash}", self.prefix);
        let mut is_silent = false;
        for store in &self.history.source.stores {
            let read = async {
                match store.size(&self.bucket, &key).await? {
                    Some(size) if size > (self.longest / 4 * 3) as u64 => {
                        Err(SourceError::TooLarge {
                            server: store.name().to_owned(),
                        })
                    }
                    Some(size) => store.read(&self.bucket, &key, 0..size).await.map(Some),
                    None => Ok(None),
                }
            };
            match read.await {
                Ok(Some(data)) if format!("{:x}", HexOf(&Sha256::digest(&data))) == hash => {
                    let file: std::sync::Arc<str> = STANDARD.encode(&data).into();
                    let mut files = self.files();
                    if files.bytes > FILE_BYTES {
                        *files = Files::default();
                    }
                    files.bytes += file.len();
                    files.known.insert(id, Some(file.clone()));
                    return Ok(Ok(file));
                }
                Ok(_) => {}
                Err(error) if error.is_fatal() => return Err(error.into()),
                Err(SourceError::TooLarge { .. }) => return Ok(Err(TOO_LONG)),
                Err(_) => is_silent = true,
            }
        }
        if is_silent {
            return Ok(Err(UNREAD));
        }
        self.files().known.insert(id, None);
        Ok(Err(NO_FILE))
    }

    fn files(&self) -> std::sync::MutexGuard<'_, Files> {
        self.files.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The text with its files, as long as the event does not get longer than `most`, and whether
/// a file was left out for that.
fn with_files(
    text: &str,
    parts: &[Result<&str, (&str, Pointer)>],
    files: &HashMap<&str, Result<std::sync::Arc<str>, Reason>>,
    (size, most): (&mut usize, usize),
    problem: &mut Option<Reason>,
) -> (String, bool) {
    let mut is_long = false;
    let bare_ones = bare(text);
    let mut whole = String::with_capacity(text.len());
    for part in parts {
        match part {
            Ok(text) => whole.push_str(text),
            Err((address, pointer)) => match files.get(pointer.hash.as_str()) {
                Some(Ok(file)) if *size + file.len() > most => {
                    *problem = (*problem).max(Some(TOO_LONG));
                    is_long = true;
                    whole.push_str(address);
                }
                Some(Ok(file)) => {
                    *size += file.len();
                    // The source has no type for text that is only base64.
                    let is_bare = pointer.mime == "application/octet-stream"
                        || bare_ones.contains(&pointer.hash);
                    if !is_bare {
                        whole.push_str(&format!("data:{};base64,", pointer.mime));
                    }
                    whole.push_str(file);
                }
                other => {
                    if let Some(Err(reason)) = other {
                        *problem = (*problem).max(Some(*reason));
                        is_long |= *reason == TOO_LONG;
                    }
                    whole.push_str(address);
                }
            },
        }
    }
    (whole, is_long)
}

struct HexOf<'a>(&'a [u8]);

impl std::fmt::LowerHex for HexOf<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// Which of the AI events have other properties here, apart from the texts. JSON can be
/// written in more than one way, so this compares the text that was copied.
pub async fn changed(
    history: &History<'_>,
    (team, here): (i64, TeamId),
    day: &str,
    ids: &[Uuid],
) -> Result<Vec<Uuid>> {
    #[derive(Deserialize)]
    struct Row {
        id: Uuid,
        properties: String,
    }
    let table = history.events()?;
    let sql = format!(
        "SELECT uuid AS id, properties FROM {} WHERE team_id = {{team:Int64}} \
         AND toDate(timestamp) = {{day:Date}} AND startsWith(event, '$ai_') \
         AND uuid IN {{uuids:Array(UUID)}} ORDER BY _timestamp",
        table.path()
    );
    let mut changed = Vec::new();
    let (mut at, mut size) = (0, OURS_AT_ONCE);
    while at < ids.len() {
        let part = &ids[at..(at + size).min(ids.len())];
        let rows = history.source.clickhouse.query(sql.clone());
        let rows = rows
            .param("team", team)
            .param("day", day)
            .param_array("uuids", part.iter().map(Uuid::to_string))
            .max_bytes(if size == 1 { EVENT_BYTES } else { ANSWER_BYTES });
        let there: Vec<Row> = match rows.all().await {
            // Large events.
            Err(error) if error.is_limit() && size > 1 => {
                size = (size / 4).max(1);
                continue;
            }
            result => result?,
        };
        at += part.len();
        // Of several versions the last one counts.
        let there: HashMap<Uuid, String> = there
            .into_iter()
            .map(|row| (row.id, row.properties))
            .collect();
        for part in our_parts(history, here, day, part).await? {
            for (id, here) in ours(history, here, day, &part).await? {
                let Some(there) = there.get(&id) else {
                    continue;
                };
                let start = there.trim_end();
                let start = start.strip_suffix('}').unwrap_or(start);
                if !here.starts_with(start) {
                    changed.push(id);
                }
            }
        }
    }
    Ok(changed)
}

/// These events in parts that fit into memory, without those that are not here.
async fn our_parts(
    history: &History<'_>,
    team: TeamId,
    day: &str,
    ids: &[Uuid],
) -> Result<Vec<Vec<Uuid>>> {
    Ok(by_size(
        &our_sizes(history, team, day, ids).await?,
        OUR_BYTES,
    ))
}

/// Bytes of the properties of these events, without those that are not here.
async fn our_sizes(
    history: &History<'_>,
    team: TeamId,
    day: &str,
    ids: &[Uuid],
) -> Result<Vec<(Uuid, u64)>> {
    #[derive(Deserialize)]
    struct Row {
        id: Uuid,
        size: u64,
    }
    let mut sizes = Vec::new();
    let at_once = history.rows_at_once(team, day).await?;
    for part in ids.chunks(AT_ONCE) {
        let rows = history.clickhouse.statement(
            "SELECT uuid AS id, toUInt64(length(properties)) AS size FROM events FINAL \
             PREWHERE uuid IN {uuids:Array(UUID)} WHERE team_id = {team:Int64} \
             AND toDate(timestamp) = {day:Date} AND startsWith(event, '$ai_') AND version = 0",
        );
        let rows = rows
            .param("team", team)
            .param("day", day)
            .param_array("uuids", part.iter().map(Uuid::to_string))
            .setting("max_block_size", at_once)
            .timeout(TIMEOUT);
        let rows: Vec<Row> = rows.rows().await?;
        sizes.extend(rows.into_iter().map(|row| (row.id, row.size)));
    }
    Ok(sizes)
}

/// How many of these fit into memory together, at least one.
fn that_fit(ids: &[Uuid], sizes: &[(Uuid, u64)], most: u64) -> usize {
    let sizes: HashMap<Uuid, u64> = sizes.iter().copied().collect();
    let mut bytes = 0;
    let fits = |id: &&Uuid| {
        bytes += sizes.get(id).copied().unwrap_or_default();
        bytes <= most
    };
    ids.iter().take_while(fits).count().max(1)
}

fn by_size(sizes: &[(Uuid, u64)], most: u64) -> Vec<Vec<Uuid>> {
    let mut parts: Vec<Vec<Uuid>> = Vec::new();
    let mut bytes = 0;
    for (id, size) in sizes {
        bytes += size;
        match parts.last_mut() {
            Some(part) if bytes <= most && part.len() < OURS_AT_ONCE => part.push(*id),
            _ => {
                parts.push(vec![*id]);
                bytes = *size;
            }
        }
    }
    parts
}

/// Properties of events that were copied.
async fn ours(
    history: &History<'_>,
    team: TeamId,
    day: &str,
    ids: &[Uuid],
) -> Result<Vec<(Uuid, String)>> {
    #[derive(Deserialize)]
    struct Row {
        id: Uuid,
        properties: String,
    }
    // Without `PREWHERE`, `FINAL` reads the texts of the whole day each time. All versions of an
    // event have its uuid, so the condition can come first.
    let rows = history.clickhouse.statement(
        "SELECT uuid AS id, properties FROM events FINAL PREWHERE uuid IN {uuids:Array(UUID)} \
         WHERE team_id = {team:Int64} AND toDate(timestamp) = {day:Date} \
         AND startsWith(event, '$ai_') AND version = 0",
    );
    let rows = rows
        .param("team", team)
        .param("day", day)
        .param_array("uuids", ids.iter().map(Uuid::to_string))
        .setting("max_block_size", history.rows_at_once(team, day).await?)
        .timeout(TIMEOUT);
    let rows: Vec<Row> = rows.rows().await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.id, row.properties))
        .collect())
}

/// Whether both have the same content. A file counts as the same if its hash is right.
fn is_same(there: &Texts, here: &Texts) -> bool {
    there.iter().zip(here).all(|pair| match pair {
        (None, None) => true,
        (Some(there), Some(here)) => {
            let quoted = || serde_json::json!(there).to_string();
            let mut rest = here.as_str();
            let is_whole = split(there).into_iter().all(|part| match part {
                Ok(text) => {
                    let next = rest.strip_prefix(text);
                    rest = next.unwrap_or(rest);
                    next.is_some()
                }
                Err((address, pointer)) => {
                    let end = rest.find('"').unwrap_or(rest.len());
                    let (file, next) = rest.split_at(end);
                    rest = next;
                    // Without the file, which the copy has noted.
                    let data = file.rsplit_once(',').map_or(file, |(_, data)| data);
                    file == address
                        || STANDARD.decode(data).is_ok_and(|data| {
                            format!("{:x}", HexOf(&Sha256::digest(&data))) == pointer.hash
                        })
                }
            });
            is_whole && rest.is_empty() || *here == quoted()
        }
        _ => false,
    })
}

#[derive(Default, Clone)]
pub struct Compared {
    /// With differences.
    pub days: BTreeSet<String>,
    pub events: i64,
    pub differ: i64,
    pub alone: i64,
}

impl Source<'_> {
    /// Compares the texts of one environment, those that the source still has.
    pub async fn compare(
        &self,
        (team, here): (i64, TeamId),
        tally: &mut Tally,
    ) -> Result<Compared> {
        #[derive(Deserialize)]
        struct Day {
            day: String,
        }
        #[derive(Deserialize)]
        struct There {
            id: Uuid,
            sum: u64,
            micros: i64,
            is_event: u8,
            has_text: u8,
        }
        #[derive(Deserialize)]
        struct Here {
            id: Uuid,
            sum: u64,
            has_text: u8,
            is_copy: u8,
        }
        let mut result = Compared::default();
        let (Some(table), Some(events)) = (self.table, self.history.events().ok()) else {
            return Ok(result);
        };
        let clickhouse = &self.history.source.clickhouse;
        let sql = format!(
            "SELECT DISTINCT toString(toDate(timestamp)) AS day FROM {} \
             WHERE team_id = {{team:Int64}} ORDER BY day",
            table.path()
        );
        let days: Vec<Day> = clickhouse.query(sql).param("team", team).all().await?;
        let text = columns(table);
        // The newest row of each. Nothing here holds more than one text in memory.
        let there = format!(
            "SELECT uuid AS id, argMax(cityHash64(arrayMap(x -> ifNull(x, ''), {text})), \
             _timestamp) AS sum, any(toUnixTimestamp64Micro(toDateTime64(timestamp, 6, 'UTC'))) \
             AS micros, argMax(toUInt8(arrayExists(x -> x IS NOT NULL, {text})), _timestamp) \
             AS has_text, toUInt8(id IN (SELECT uuid FROM {} WHERE team_id = {{team:Int64}} \
             AND toDate(timestamp) = {{day:Date}} AND startsWith(event, '$ai_'))) AS is_event \
             FROM {} WHERE team_id = {{team:Int64}} AND toDate(timestamp) = {{day:Date}} \
             GROUP BY uuid",
            events.path(),
            table.path()
        );
        // Each by itself: a function over the names would hold the properties once for each.
        let texts = TEXTS.map(|(name, _)| format!("JSONExtractRaw(small, '{name}')"));
        let names = TEXTS.map(|(name, _)| format!("'\"{name}\"'"));
        // The sum of large ones is 0, so they are looked at one by one.
        let ours = format!(
            "SELECT uuid AS id, if({LARGE}, '', properties) AS small, [{}] AS texts, \
             if({LARGE}, 0, cityHash64(texts)) AS sum, \
             toUInt8(if({LARGE}, multiSearchAny(properties, [{}]), \
             arrayExists(x -> x != '', texts))) AS has_text, \
             toUInt8(version = 0) AS is_copy FROM events FINAL WHERE team_id = {{team:Int64}} \
             AND toDate(timestamp) = {{day:Date}} AND startsWith(event, '$ai_')",
            texts.join(", "),
            names.join(", ")
        );
        let ours = format!("SELECT id, sum, has_text, is_copy FROM ({ours})");
        for Day { day } in days {
            let there = clickhouse.query(there.clone());
            let there = there.param("team", team).param("day", &day);
            let there = there.setting("max_block_size", 256).max_rows(MOST_EVENTS);
            let there: Vec<There> = there.all().await?;
            let here_rows = self.history.clickhouse.statement(ours.clone());
            let here_rows = here_rows.param("team", here).param("day", &day);
            let here_rows: Vec<Here> = here_rows
                .setting(
                    "max_block_size",
                    self.history.rows_at_once(here, &day).await?.min(256),
                )
                .timeout(TIMEOUT)
                .rows()
                .await?;
            let known: HashMap<Uuid, Here> =
                here_rows.into_iter().map(|row| (row.id, row)).collect();
            let mut differ = Vec::new();
            for row in there {
                let Some(ours) = known.get(&row.id) else {
                    // An event that is not here is a finding of its own.
                    if row.is_event == 0 {
                        result.alone += 1;
                        tally.add(ALONE, row.id);
                    }
                    continue;
                };
                result.events += i64::from(row.has_text != 0);
                if ours.is_copy != 0 && ours.sum != row.sum {
                    differ.push((row.id, row.micros));
                } else if ours.is_copy == 0 && ours.has_text < row.has_text {
                    result.differ += 1;
                    result.days.insert(day.clone());
                    tally.add(DIFFER, row.id);
                }
            }
            for id in self.look_at((team, here), &day, &differ).await? {
                result.differ += 1;
                result.days.insert(day.clone());
                tally.add(DIFFER, id);
            }
        }
        Ok(result)
    }

    /// Compares the texts themselves: files are elsewhere at the source, and JSON can be
    /// written in more than one way. Returns those that differ.
    async fn look_at(
        &self,
        (team, here): (i64, TeamId),
        day: &str,
        ids: &[(Uuid, i64)],
    ) -> Result<Vec<Uuid>> {
        let mut differ = Vec::new();
        let (mut at, mut size) = (0, OURS_AT_ONCE);
        while at < ids.len() {
            let part = &ids[at..(at + size).min(ids.len())];
            let events: Vec<SourceEvent> = part
                .iter()
                .map(|(uuid, timestamp)| SourceEvent::only_key(*uuid, *timestamp))
                .collect();
            let events: Vec<&SourceEvent> = events.iter().collect();
            let limit = if size == 1 { EVENT_BYTES } else { ANSWER_BYTES };
            let there = match self.query(team, &events, false, limit).await {
                Err(super::HistoryError::Source(error)) if error.is_limit() && size > 1 => {
                    size = (size / 4).max(1);
                    continue;
                }
                result => result?,
            };
            at += part.len();
            let uuids: Vec<Uuid> = part.iter().map(|(uuid, _)| *uuid).collect();
            let mut same = BTreeSet::new();
            for part in our_parts(self.history, here, day, &uuids).await? {
                for (uuid, properties) in ours(self.history, here, day, &part).await? {
                    let here = texts(&properties).unwrap_or_default();
                    if there.get(&uuid).is_some_and(|there| is_same(there, &here)) {
                        same.insert(uuid);
                    }
                }
            }
            // One that is not in `there` has expired since.
            let differs = |uuid: &Uuid| there.contains_key(uuid) && !same.contains(uuid);
            differ.extend(uuids.into_iter().filter(differs));
        }
        Ok(differ)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const HASH: &str = "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae";

    #[test]
    fn texts_go_back_into_the_properties() {
        let none = || [const { None }; 6];
        let mut texts = none();
        texts[0] = Some(r#"[{"a":9007199254740993}]"#.into());
        texts[2] = Some("not JSON".into());
        let mut properties = String::from(r#"{"one":1.0} "#);
        add(&mut properties, &texts);
        assert_eq!(
            properties,
            r#"{"one":1.0,"$ai_input":[{"a":9007199254740993}],"$ai_output_choices":"not JSON"}"#
        );
        let mut empty = String::from("{}");
        texts[2] = None;
        add(&mut empty, &texts);
        assert_eq!(empty, r#"{"$ai_input":[{"a":9007199254740993}]}"#);
        assert_eq!(super::texts(&empty), Some(texts.clone()));
        let mut cut = String::from(r#"{"cut":"of"#);
        add(&mut cut, &texts);
        assert_eq!(cut, r#"{"cut":"of"#);
        assert_eq!(super::texts(r#"{"other":"$ai_input"}"#), None);
        assert!(is_same(&texts, &texts));
        assert!(!is_same(&texts, &none()));
    }

    #[test]
    fn one_file_many_times_does_not_fill_the_memory() {
        let address = format!("phaiblob://v1/sha256/{HASH}?mime=image%2Fpng&size=3");
        let raw = format!("[{}]", vec![format!("\"{address}\""); 1000].join(","));
        let parts = split(&raw);
        let file: std::sync::Arc<str> = "x".repeat(10_000).into();
        let files = HashMap::from([(HASH, Ok(file))]);
        let (mut size, mut problem) = (raw.len(), None);
        let most = raw.len() + 55_000;
        let room = (&mut size, most);
        let (whole, is_long) = with_files(&raw, &parts, &files, room, &mut problem);
        assert_eq!((problem, is_long), (Some(TOO_LONG), true));
        assert_eq!(whole.matches("base64,xxx").count(), 5);
        assert_eq!(whole.matches(&address).count(), 995);
        assert!(serde_json::from_str::<IgnoredAny>(&whole).is_ok());
        // With room for all of them nothing is left out.
        let (mut size, mut problem) = (raw.len(), None);
        let room = (&mut size, usize::MAX);
        let (whole, is_long) = with_files(&raw, &parts, &files, room, &mut problem);
        assert_eq!(whole.matches("base64,xxx").count(), 1000);
        assert_eq!((problem, is_long), (None, false));
        // One that is in no store does not hide that another one is too long.
        let lost = "0".repeat(64);
        let raw = format!("[\"{address}\",\"{}\"]", address.replace(HASH, &lost));
        let files = HashMap::from([(HASH, Err(TOO_LONG)), (&*lost, Err(NO_FILE))]);
        let (mut size, mut problem) = (raw.len(), None);
        let room = (&mut size, usize::MAX);
        let (whole, is_long) = with_files(&raw, &split(&raw), &files, room, &mut problem);
        assert_eq!((whole, is_long), (raw.clone(), true));
    }

    #[test]
    fn large_events_are_read_in_small_parts() {
        let ids: Vec<Uuid> = (0..120).map(Uuid::from_u128).collect();
        let sizes = |size: u64| ids.iter().map(|id| (*id, size)).collect::<Vec<_>>();
        for (size, count) in [(1, 3), (10, 12), (99, 120), (5000, 120)] {
            let parts = by_size(&sizes(size), 100);
            assert_eq!(parts.len(), count, "{size}");
            assert_eq!(parts.concat(), ids);
        }
        assert!(by_size(&[], 100).is_empty());
    }

    #[test]
    fn only_so_many_of_our_events_are_held_together() {
        let ids: Vec<Uuid> = (0..5).map(Uuid::from_u128).collect();
        // The first one is not here.
        let sizes: Vec<_> = ids[1..].iter().map(|id| (*id, 40)).collect();
        assert_eq!(that_fit(&ids, &sizes, 100), 3);
        assert_eq!(that_fit(&ids, &sizes, 160), 5);
        // One that is too large alone is taken alone, so that there is an end.
        assert_eq!(that_fit(&ids[1..], &sizes, 30), 1);
    }

    #[test]
    fn files_are_found_and_compared_by_their_hash() {
        let address = format!("phaiblob://v1/sha256/{HASH}?mime=image%2Fpng&size=3");
        let raw = format!(r#"[{{"url":"{address}"}},"phaiblob://v2/other"]"#);
        let parts = split(&raw);
        assert_eq!(parts.len(), 3);
        let pointer = &parts[1].as_ref().unwrap_err().1;
        assert_eq!((&*pointer.hash, &*pointer.mime), (HASH, "image/png"));
        let there: Texts = [Some(raw.clone()), None, None, None, None, None];
        let here = |text: &str| -> Texts {
            let text = raw.replace(&address, text);
            [Some(text), None, None, None, None, None]
        };
        assert!(is_same(&there, &here("data:image/png;base64,Zm9v")));
        assert!(is_same(&there, &here("Zm9v")));
        assert!(is_same(&there, &there));
        assert!(!is_same(&there, &here("data:image/png;base64,YmFy")));

        assert!(bare(&raw).is_empty());
        let one = BTreeSet::from([HASH.to_owned()]);
        for (value, is_bare) in [
            (
                json!({"type": "base64", "media_type": "image/png", "data": address}),
                true,
            ),
            (
                json!({"type": "url", "media_type": "image/png", "data": address}),
                false,
            ),
            (
                json!({"type": "base64", "media_type": 1, "data": address}),
                false,
            ),
            (json!({"data": address, "mimeType": "image/png"}), true),
            (
                json!({"mime_type": "image/png", "mimeType": 1, "data": address}),
                true,
            ),
            (
                json!({"input_audio": {"data": address, "format": "wav"}}),
                true,
            ),
            (
                json!({"input_audio": [{"data": address, "format": "wav"}]}),
                true,
            ),
            (json!({"other": {"data": address, "format": "wav"}}), false),
            (
                json!({"mimeType": "image/png", "data": {"data": address}}),
                false,
            ),
        ] {
            let text = json!([{"source": value}, null, 1.5, -1, true]).to_string();
            assert_eq!(
                bare(&text),
                if is_bare {
                    one.clone()
                } else {
                    BTreeSet::new()
                },
                "{text}"
            );
            assert!(bare(&text[..text.len() - 1]).is_empty(), "cut: {text}");
            assert!(bare(&format!("{text} x")).is_empty(), "more: {text}");
            let escaped = text.replace('/', "\\/");
            assert_eq!(bare(&escaped), bare(&text), "{escaped}");
        }
    }
}
