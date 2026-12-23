//! Source maps: uploaded by `posthog-cli`, or loaded from where the script is. And what
//! apps for phones and compiled programs have in their place.

use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use app_core::blob::BlobError;
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use bytes::Bytes;
use futures::StreamExt as _;
use serde::Deserialize;
use sha2::{Digest, Sha512};
use sqlx::Row as _;
use symbolic::sourcemapcache::{ScopeLookupResult, SourceMapCache, SourcePosition};
use symbolic::symcache::SymCache;
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::fetch::{Fetcher, Room};
use crate::reader;
use crate::stack::{self, Line, MAX_NAME, Place, ScriptRef, brief, hex};

/// Of the script and its map together. Working on one needs several times as much.
const MAX_UNPACKED: usize = 80 << 20;
/// Lines of code before and after the place.
const CONTEXT_LINES: usize = 15;
/// For all scripts of a batch, as events wait for it.
const FETCH_TIME: Duration = Duration::from_secs(10);
const FETCHES: usize = 8;
/// How long a server that did not answer is left alone.
const REST: Duration = Duration::from_secs(10 * 60);
/// For the maps from the web of one project in that time, in milliseconds. All projects wait
/// for them, and strangers can name as many as they like. Uploads have no such limit, as each
/// is read once.
const MAX_WAIT: u64 = 60_000;
/// When the maps of a batch take more memory than this, the rest is left out.
const MAX_HELD: usize = 96 << 20;
/// For maps that were read, in bytes.
const LEAST_CACHE: u64 = 32 << 20;
/// Places of one frame. Usually there are one to five.
const MAX_PLACES: usize = 100;
/// More or less, of a place in a map that was read. One byte can make one.
const TOKEN: usize = 32;
/// Of a Hermes map.
const MAX_TOKENS: usize = 8 << 20;
/// After the key of a file: what the reader made of it, so that it is read once.
pub(crate) const QUICK: &str = ".quick";
/// Of `posthog-cli`: name, version, kind, compression.
const MAGIC: &[u8] = b"posthog_error_tracking";
const SOURCE_AND_MAP: u32 = 2;
pub(crate) const HERMES_MAP: u32 = 3;
pub(crate) const PROGUARD: u32 = 4;
/// Archives with a program for Apple or Linux.
pub(crate) const DSYM: u32 = 5;
pub(crate) const ELF: u32 = 6;
const DAMAGED: &str = "The uploaded file is damaged";

pub fn new_key() -> String {
    format!("symbolsets/{}", Uuid::now_v7())
}

/// Packs a script and its map like `posthog-cli`.
pub fn pack(script: &str, map: &str) -> std::io::Result<Vec<u8>> {
    let mut plain = Vec::with_capacity(script.len() + map.len() + 16);
    for part in [script, map] {
        plain.extend((part.len() as u64).to_le_bytes());
        plain.extend(part.as_bytes());
    }
    pack_as(SOURCE_AND_MAP, &plain)
}

pub(crate) fn pack_as(kind: u32, plain: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut packed = MAGIC.to_vec();
    packed.extend(2u32.to_le_bytes());
    packed.extend(kind.to_le_bytes());
    packed.push(1);
    packed.extend(zstd::encode_all(plain, 3)?);
    Ok(packed)
}

/// Whether it has a program, which only the reader may unpack.
fn is_program(file: &[u8]) -> bool {
    let kind = file.strip_prefix(MAGIC).and_then(|rest| rest.get(4..8));
    file.starts_with(b"PK")
        || kind.is_some_and(|kind| [DSYM, ELF].iter().any(|k| k.to_le_bytes() == kind))
}

/// The kind and what is in it.
pub(crate) fn unpack(data: &[u8], most: usize) -> Result<(u32, Vec<u8>), &'static str> {
    let data = data
        .strip_prefix(MAGIC)
        .ok_or("The uploaded file is not from posthog-cli")?;
    let number = |at: usize| {
        let bytes = data.get(at..at + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let (version, kind) = (number(0).ok_or(DAMAGED)?, number(4).ok_or(DAMAGED)?);
    if ![SOURCE_AND_MAP, HERMES_MAP, PROGUARD, DSYM, ELF].contains(&kind) {
        return Err("Symbols of this kind are not supported");
    }
    let (is_packed, data) = match version {
        1 => (false, &data[8..]),
        2 => (data.get(8) == Some(&1), data.get(9..).ok_or(DAMAGED)?),
        _ => return Err("The uploaded file is from a newer version of posthog-cli"),
    };
    let mut plain = vec![];
    if is_packed {
        let decoder = zstd::Decoder::with_buffer(data).map_err(|_| DAMAGED)?;
        let mut decoder = decoder.take(most as u64 + 1);
        decoder.read_to_end(&mut plain).map_err(|_| DAMAGED)?;
    } else {
        plain.extend_from_slice(data);
    }
    if plain.len() > most {
        return Err("The source map is too large");
    }
    Ok((kind, plain))
}

pub(crate) fn script_and_map(plain: &[u8]) -> Result<(String, String), &'static str> {
    let mut rest = plain;
    let mut part = || {
        let (length, after) = rest.split_first_chunk::<8>()?;
        let length = usize::try_from(u64::from_le_bytes(*length)).ok()?;
        let (part, after) = after.split_at_checked(length)?;
        rest = after;
        String::from_utf8(part.to_vec()).ok()
    };
    let (script, map) = (part().ok_or(DAMAGED)?, part().ok_or(DAMAGED)?);
    Ok((script, map))
}

/// Symbols in a form that is quick to look into.
pub enum Map {
    Script {
        data: Vec<u8>,
        /// Sources that the bundler says are not of the app.
        ignored: HashSet<String>,
        starts: Starts,
    },
    /// Of React Native.
    Hermes {
        map: HermesMap,
        size: usize,
        starts: Starts,
    },
    /// Of Android.
    Proguard { data: Vec<u8> },
    /// Of iOS, macOS and native code.
    Program {
        data: Vec<u8>,
        /// By their paths at the time of building.
        sources: HashMap<String, String>,
        starts: Starts,
    },
}

/// What the reader made of a file, as it is stored: the kind, some JSON, and the data of
/// `symbolic`.
pub(crate) struct Quick;

impl Quick {
    /// The JSON is the names of the sources that are not of the app.
    pub const SCRIPT: u8 = 1;
    /// The JSON is the sources by their paths. The names of functions are readable, which
    /// they were not in the first version, 2.
    pub const PROGRAM: u8 = 4;
    /// The JSON says nothing.
    pub const PROGUARD: u8 = 3;

    /// Writes all but the data.
    pub fn start(out: &mut impl Write, kind: u8, json: &[u8]) -> std::io::Result<()> {
        out.write_all(&[kind])?;
        out.write_all(&(json.len() as u64).to_le_bytes())?;
        out.write_all(json)
    }

    /// None if it is cut off, or another version made it.
    pub fn read(mut from: impl Read) -> Option<Map> {
        let mut start = [0; 9];
        from.read_exact(&mut start).ok()?;
        let [kind, length @ ..] = start;
        let mut json = vec![];
        let mut first = from.by_ref().take(u64::from_le_bytes(length));
        first.read_to_end(&mut json).ok()?;
        let mut data = vec![];
        from.read_to_end(&mut data).ok()?;
        Self::map(kind, &json, data)
    }

    /// Like `read`, but without a copy of the data.
    fn take(mut all: Vec<u8>) -> Option<Map> {
        let (start, rest) = all.split_first_chunk::<9>()?;
        let [kind, length @ ..] = *start;
        let length = usize::try_from(u64::from_le_bytes(length)).ok()?;
        let json = rest.get(..length)?.to_vec();
        all.drain(..9 + length);
        Self::map(kind, &json, all)
    }

    fn map(kind: u8, json: &[u8], data: Vec<u8>) -> Option<Map> {
        let starts = Starts::default();
        match kind {
            Self::SCRIPT => {
                SourceMapCache::parse(&data).ok()?;
                let ignored = serde_json::from_slice(json).ok()?;
                Some(Map::Script {
                    data,
                    ignored,
                    starts,
                })
            }
            Self::PROGRAM => {
                SymCache::parse(&data).ok()?;
                let sources = serde_json::from_slice(json).ok()?;
                Some(Map::Program {
                    data,
                    sources,
                    starts,
                })
            }
            Self::PROGUARD => {
                proguard::ProguardCache::parse(&data).ok()?;
                Some(Map::Proguard { data })
            }
            _ => None,
        }
    }
}

/// Where in the source an address of a program is.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramPlace {
    /// Without what it takes and gives back.
    pub name: String,
    pub full_name: String,
    pub path: Option<String>,
    /// 0: unknown.
    pub line: u32,
    pub context: Option<stack::Context>,
}

/// A text that refuses to get longer than [`MAX_NAME`].
struct Short(String);

impl std::fmt::Write for Short {
    fn write_str(&mut self, part: &str) -> std::fmt::Result {
        if self.0.len() + part.len() > MAX_NAME {
            return Err(std::fmt::Error);
        }
        self.0.push_str(part);
        Ok(())
    }
}

/// The name of a function in Rust as it was written, else none. Names can refer to their own
/// parts, so that 200 bytes become a million letters. Such ones stay as they are.
pub(crate) fn rust_name(name: &str) -> Option<String> {
    if name.len() > MAX_NAME {
        return None;
    }
    let found = rustc_demangle::try_demangle(name).ok()?;
    let mut short = Short(String::new());
    let written = std::fmt::write(&mut short, format_args!("{found:#}"));
    written.is_ok().then_some(short.0)
}

/// A name that anybody can send. Those of C++ stay as they are: reading one of 100 bytes can
/// take days, so only the reader does it.
pub fn demangled(name: &str) -> String {
    brief(rust_name(name).as_deref().unwrap_or(name))
}

/// Between the name of a function and the one with all that it takes, in the symbols of a
/// program.
pub(crate) const FULL_NAME: char = '\n';

pub enum HermesMap {
    WithNames(Box<sourcemap::SourceMapHermes>),
    /// Made without Metro. It has places only.
    Places(Box<sourcemap::SourceMap>),
}

/// What a frame of Java was before ProGuard.
#[derive(Debug, Clone, PartialEq)]
pub struct JavaPlace {
    pub class: String,
    pub method: String,
    pub file: Option<String>,
    pub line: u32,
}

#[derive(Deserialize)]
struct Ignored {
    /// Sets, as anybody can write the same number millions of times.
    #[serde(default, rename = "ignoreList")]
    new: HashSet<usize>,
    #[serde(default, rename = "x_google_ignoreList")]
    old: HashSet<usize>,
    #[serde(default)]
    sources: Vec<Option<String>>,
}

impl Map {
    pub async fn read(packed: Bytes) -> Result<Self, &'static str> {
        const WRONG: &str = "The uploaded file cannot be read";
        if is_program(&packed) {
            let answer = reader::read(Quick::PROGRAM, packed.to_vec()).await?;
            return Quick::take(answer).ok_or("The symbols cannot be read");
        }
        // A panic in a parser is one bad file, not the end of ingestion.
        let plain =
            tokio::task::spawn_blocking(move || -> Result<Result<_, Self>, &'static str> {
                Ok(match unpack(&packed, MAX_UNPACKED)? {
                    (HERMES_MAP, plain) => Err(Self::hermes(&plain)?),
                    (PROGUARD, plain) => Ok((Quick::PROGUARD, plain)),
                    (_, plain) => Ok((Quick::SCRIPT, plain)),
                })
            });
        let (kind, plain) = match plain.await.unwrap_or(Err(WRONG))? {
            Ok(file) => file,
            Err(map) => return Ok(map),
        };
        Quick::take(reader::read(kind, plain).await?).ok_or(WRONG)
    }

    /// What was made of a file, to be stored. Hermes maps have no such form.
    fn pack_quick(&self) -> Option<std::io::Result<Vec<u8>>> {
        let pack = |kind, json: serde_json::Result<Vec<u8>>, data: &[u8]| {
            let mut packed = zstd::Encoder::new(vec![], 1)?;
            Quick::start(&mut packed, kind, &json?)?;
            packed.write_all(data)?;
            packed.finish()
        };
        match self {
            Self::Script { data, ignored, .. } => {
                Some(pack(Quick::SCRIPT, serde_json::to_vec(ignored), data))
            }
            Self::Program { data, sources, .. } => {
                Some(pack(Quick::PROGRAM, serde_json::to_vec(sources), data))
            }
            Self::Proguard { data } => Some(pack(Quick::PROGUARD, Ok(b"null".to_vec()), data)),
            Self::Hermes { .. } => None,
        }
    }

    /// None if another version of the reader made it.
    fn read_quick(packed: &[u8]) -> Option<Self> {
        let plain = zstd::Decoder::with_buffer(packed).ok()?;
        Quick::read(plain.take((MAX_UNPACKED as u64 + reader::MAX_ANSWER) * 2))
    }

    /// The memory that it takes, more or less.
    fn size(&self) -> usize {
        match self {
            Self::Script { data, .. } | Self::Proguard { data } => data.len(),
            Self::Hermes { size, .. } => *size,
            Self::Program { data, sources, .. } => {
                let sources = sources.iter().map(|(path, text)| path.len() + text.len());
                data.len() + sources.sum::<usize>()
            }
        }
    }

    fn hermes(text: &[u8]) -> Result<Self, &'static str> {
        #[derive(Deserialize)]
        struct Marks {
            x_hermes_function_offsets: Option<serde::de::IgnoredAny>,
        }
        const WRONG: &str = "The Hermes source map cannot be read";
        // Commas and semicolons are between its places.
        let places = text.iter().filter(|byte| matches!(byte, b',' | b';'));
        if places.count() > MAX_TOKENS {
            return Err("The Hermes source map has too many places");
        }
        let map = match sourcemap::decode_slice(text).map_err(|_| WRONG)? {
            sourcemap::DecodedMap::Hermes(map) => HermesMap::WithNames(Box::new(map)),
            sourcemap::DecodedMap::Regular(map)
                if serde_json::from_slice::<Marks>(text)
                    .is_ok_and(|marks| marks.x_hermes_function_offsets.is_some()) =>
            {
                HermesMap::Places(Box::new(map))
            }
            _ => return Err("The source map is not from Hermes"),
        };
        let tokens = match &map {
            HermesMap::WithNames(map) => map.get_token_count(),
            HermesMap::Places(map) => map.get_token_count(),
        };
        Ok(Self::Hermes {
            map,
            size: text.len() + tokens as usize * TOKEN,
            starts: Starts::default(),
        })
    }

    /// Of a position in the code that Hermes made. It counts from 0.
    pub fn find_in_hermes(&self, position: u32) -> Option<Place> {
        let Self::Hermes { map, starts, .. } = self else {
            return None;
        };
        let (token, function) = match map {
            HermesMap::WithNames(map) => (
                map.lookup_token(0, position)?,
                map.get_original_function_name(position),
            ),
            HermesMap::Places(map) => (map.lookup_token(0, position)?, None),
        };
        let line = token.get_src_line();
        let source = token.get_source_view().map(sourcemap::SourceView::source);
        Some(Place {
            line: line.saturating_add(1),
            column: token.get_src_col().saturating_add(1),
            source: token.get_source().map(brief),
            function: function.map(brief),
            context: source.and_then(|source| starts.around(source, line as usize)),
            is_ignored: false,
        })
    }

    /// Several if functions were put into one. Empty if the mapping does not know it.
    pub fn find_in_java(
        &self,
        class: &str,
        method: &str,
        line: u32,
        file: Option<&str>,
    ) -> Vec<JavaPlace> {
        let Self::Proguard { data } = self else {
            return vec![];
        };
        let Ok(cache) = proguard::ProguardCache::parse(data) else {
            return vec![];
        };
        let line = line as usize;
        let frame = match file {
            Some(file) => proguard::StackFrame::with_file(class, method, line, file),
            None => proguard::StackFrame::new(class, method, line),
        };
        let places = cache.remap_frame(&frame).map(|place| JavaPlace {
            class: brief(place.class()),
            method: brief(place.method()),
            file: place.file().map(brief),
            line: u32::try_from(place.line()).unwrap_or(0),
        });
        places.take(MAX_PLACES).collect()
    }

    pub fn java_class(&self, class: &str) -> Option<String> {
        let Self::Proguard { data } = self else {
            return None;
        };
        let cache = proguard::ProguardCache::parse(data).ok()?;
        cache.remap_class(class).map(brief)
    }

    /// By an address from the start of the program. The function that was called first comes
    /// first, if several were put into one.
    pub fn find_in_program(&self, address: u64) -> Vec<ProgramPlace> {
        let Self::Program {
            data,
            sources,
            starts,
        } = self
        else {
            return vec![];
        };
        let Ok(cache) = SymCache::parse(data) else {
            return vec![];
        };
        let places = cache.lookup(address).take(MAX_PLACES).map(|found| {
            let name = found.function().name();
            let (name, full_name) = name.split_once(FULL_NAME).unwrap_or((name, name));
            let path = found.file().map(|file| file.full_path());
            let source = path.as_deref().and_then(|path| source_of(sources, path));
            let line = (found.line() as usize).saturating_sub(1);
            ProgramPlace {
                name: brief(name),
                full_name: brief(full_name),
                line: found.line(),
                context: source.and_then(|source| starts.around(source, line)),
                path: path.as_deref().map(brief),
            }
        });
        let mut places: Vec<_> = places.collect();
        places.reverse();
        places
    }

    /// Of a place in the script. Numbers from 1.
    pub fn find(&self, line: u32, column: u32) -> Option<Place> {
        let Self::Script {
            data,
            ignored,
            starts,
        } = self
        else {
            return None;
        };
        let cache = SourceMapCache::parse(data).ok()?;
        let position = SourcePosition::new(line.saturating_sub(1), column.saturating_sub(1));
        let found = cache.lookup(position)?;
        let function = match found.scope() {
            ScopeLookupResult::NamedScope(name) => Some(brief(name)),
            ScopeLookupResult::AnonymousScope => Some("<anonymous>".to_owned()),
            ScopeLookupResult::Unknown => None,
        };
        let file = found.file();
        let name = file.as_ref().and_then(|file| file.name());
        let context = file.as_ref().and_then(|file| file.source());
        let context = context.and_then(|source| starts.around(source, found.line() as usize));
        Some(Place {
            line: found.line() + 1,
            column: found.column() + 1,
            // Looking for a name takes longer the longer it is.
            is_ignored: !ignored.is_empty() && name.is_some_and(|name| ignored.contains(name)),
            source: name.map(brief),
            function,
            context,
        })
    }
}

/// Swift writes some paths without their first part. Then the name of the file is enough, if
/// only one has it.
fn source_of<'a>(sources: &'a HashMap<String, String>, path: &str) -> Option<&'a str> {
    if let Some(source) = sources.get(path) {
        return Some(source);
    }
    let name = stack::file_name(path);
    let mut all = sources
        .iter()
        .filter(|(path, _)| stack::file_name(path) == name);
    let found = all.next()?;
    all.next().is_none().then_some(found.1)
}

/// The sources of a map that are not of the app. Only for the reader: the names can take
/// many times the memory of the map.
pub(crate) fn ignored(map: &str) -> HashSet<String> {
    let mut ignored = HashSet::new();
    if (map.contains("\"ignoreList\"") || map.contains("\"x_google_ignoreList\""))
        && let Ok(list) = serde_json::from_str::<Ignored>(map)
    {
        let all = list.new.union(&list.old);
        let names = all.filter_map(|index| list.sources.get(*index)?.clone());
        ignored.extend(names);
    }
    ignored
}

/// Where lines start in the sources of a map, so that the end of a long source is found as
/// quickly as its start. By the place of the source in memory, which stays the same.
#[derive(Default)]
pub struct Starts(Mutex<HashMap<usize, Arc<Marks>>>);

/// Some lines, from 0, and the byte where each starts: one for every `STEP` bytes or so.
struct Marks(Vec<(usize, usize)>);

const STEP: usize = 64 << 10;

impl Marks {
    fn new(source: &str) -> Self {
        let mut marks = vec![(0, 0)];
        let mut line = 0;
        let mut last = 0;
        for (at, _) in source.match_indices('\n') {
            line += 1;
            if at + 1 - last >= STEP {
                last = at + 1;
                marks.push((line, last));
            }
        }
        // As if there were one more line after a long last one.
        if source.len() - last >= STEP {
            marks.push((line + 1, source.len()));
        }
        Self(marks)
    }

    /// The start of the next line. Never looks further than `STEP`.
    fn next(&self, source: &str, line: usize, start: usize) -> usize {
        let after = self.0.partition_point(|(known, _)| *known <= line);
        match self.0.get(after) {
            Some((next, at)) if *next == line + 1 => *at,
            _ => match source[start..].find('\n') {
                Some(length) => start + length + 1,
                None => source.len(),
            },
        }
    }
}

impl Starts {
    /// `line` from 0.
    fn around(&self, source: &str, line: usize) -> Option<stack::Context> {
        let marks = {
            let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            match all.entry(source.as_ptr().addr()) {
                Entry::Occupied(marks) => marks.get().clone(),
                Entry::Vacant(place) => place.insert(Arc::new(Marks::new(source))).clone(),
            }
        };
        let first = line.saturating_sub(CONTEXT_LINES);
        let known = marks.0.partition_point(|(known, _)| *known <= first);
        let (mut at, mut start) = marks.0.get(known.checked_sub(1)?).copied()?;
        let mut lines = vec![];
        while start < source.len() && at <= line + CONTEXT_LINES {
            let next = marks.next(source, at, start);
            if at >= first {
                let text = &source[start..next];
                let text = text.strip_suffix('\n').unwrap_or(text);
                let text = text.strip_suffix('\r').unwrap_or(text);
                lines.push(Line::new(u32::try_from(at + 1).unwrap_or(u32::MAX), text));
            }
            at += 1;
            start = next;
        }
        if lines.len() <= line - first {
            return None;
        }
        let after = lines.split_off(line - first + 1);
        let line = lines.pop()?;
        Some(stack::Context {
            before: lines,
            line,
            after,
        })
    }
}

/// Why there is no map.
#[derive(Debug, Clone)]
pub struct Missing {
    pub reason: String,
    /// The script may be as it was written, so that it needs none.
    pub may_be_plain: bool,
}

type Loaded = Result<Arc<Map>, Missing>;

/// By chunk id or address.
pub type Maps = HashMap<String, Loaded>;

struct Known {
    file_key: Option<String>,
    size: i64,
    is_ready: bool,
    failure: Option<String>,
    is_due: bool,
    is_fetched: bool,
}

pub struct Symbols {
    context: Context,
    /// By their key in the file store, which always means the same file.
    maps: moka::future::Cache<String, Loaded>,
    /// Large maps need much memory while they are read.
    reading: Semaphore,
    fetcher: Fetcher,
    /// Addresses that did not answer in time.
    late: moka::sync::Cache<(TeamId, String), ()>,
    /// How long events waited for what comes from the web.
    waited: moka::sync::Cache<TeamId, Arc<AtomicU64>>,
}

impl Symbols {
    pub fn new(context: Context) -> Self {
        let room = (context.config.cache_bytes / 8).max(LEAST_CACHE);
        let maps = moka::future::Cache::builder()
            .max_capacity(room)
            .weigher(move |key: &String, map: &Loaded| {
                let size = map.as_ref().map_or(0, |map| map.size()) + key.len() + 200;
                let size = match map.as_deref() {
                    // One of any size may stay, as reading it again takes seconds.
                    Ok(Map::Hermes { .. }) => (size as u64).min(room),
                    _ => size as u64,
                };
                u32::try_from(size).unwrap_or(u32::MAX)
            })
            .time_to_idle(Duration::from_secs(30 * 60))
            .build();
        Self {
            fetcher: Fetcher::new(&context.config.network()),
            context,
            maps,
            reading: Semaphore::new(1),
            late: moka::sync::Cache::builder()
                .max_capacity(100_000)
                .time_to_live(REST)
                .build(),
            waited: moka::sync::Cache::builder()
                .max_capacity(100_000)
                .time_to_live(REST)
                .build(),
        }
    }

    /// The maps for these scripts. An error means that Postgres or the files do not
    /// answer, and that it should be tried again. `may_take_long`: also those that nobody has
    /// read yet, and from the web. Otherwise their names are given back too.
    pub async fn load(
        &self,
        team: TeamId,
        scripts: &[ScriptRef],
        may_take_long: bool,
    ) -> Result<(Maps, HashSet<String>), ApiError> {
        let mut names = HashSet::new();
        for script in scripts {
            names.extend(script.chunk_id.clone());
            names.extend(script.url.clone());
        }
        if names.is_empty() {
            return Ok(Default::default());
        }
        let known = self.known(team, &names).await?;
        let mut maps = Maps::new();
        let mut open = HashSet::new();
        let mut held = 0;
        let mut known: Vec<_> = known.into_iter().collect();
        // Uploads first, as anybody can name scripts.
        known.sort_by(|(a, x), (b, y)| (x.is_fetched, x.size, a).cmp(&(y.is_fetched, y.size, b)));
        for (name, known) in &known {
            let failure = known.failure.clone().filter(|_| !known.is_due);
            if let (Some(key), true, None) = (&known.file_key, known.is_ready, &failure) {
                let map = match held > MAX_HELD {
                    true => Err(missing("Too many large source maps at once")),
                    false => match self.map(team, key, known, may_take_long).await? {
                        Some(map) => map,
                        None => {
                            open.insert(name.clone());
                            continue;
                        }
                    },
                };
                held += map.as_ref().map_or(0, |map| map.size());
                maps.insert(name.clone(), map);
            } else if let Some(reason) = failure {
                let may_be_plain = known.is_fetched && reason == crate::fetch::NO_MAP;
                maps.insert(
                    name.clone(),
                    Err(Missing {
                        reason,
                        may_be_plain,
                    }),
                );
            }
        }
        // Only what has no uploaded map.
        let mut wanted = HashSet::new();
        for script in scripts {
            let has_chunk = script
                .chunk_id
                .as_ref()
                .is_some_and(|id| maps.contains_key(id) || open.contains(id));
            if let Some(url) = &script.url
                && !has_chunk
                && !maps.contains_key(url)
                && !open.contains(url)
            {
                wanted.insert(url.clone());
            }
        }
        let waited = self.waited.get_with(team, Arc::default);
        wanted.retain(|url| !self.late.contains_key(&(team, url.clone())));
        if wanted.is_empty() || waited.load(Ordering::Relaxed) > MAX_WAIT {
            return Ok((maps, open));
        }
        if !may_take_long {
            open.extend(wanted);
            return Ok((maps, open));
        }
        let start = tokio::time::Instant::now();
        let end = start + FETCH_TIME;
        let room = Room::default();
        let fetched = futures::stream::iter(wanted).map(|url| async {
            // Its turn came too late, which says nothing about its server.
            if tokio::time::Instant::now() >= end {
                return None;
            }
            let fetched = tokio::time::timeout_at(end, self.fetcher.script(&url, &room)).await;
            Some((url, fetched))
        });
        let mut fetched = std::pin::pin!(fetched.buffer_unordered(FETCHES));
        while let Some(done) = fetched.next().await {
            let Some((url, fetched)) = done else { continue };
            let Ok(fetched) = fetched else {
                self.late.insert((team, url), ());
                continue;
            };
            let size = match &fetched {
                Ok(script) => script.text.len() + script.map.len(),
                // It says nothing about this script.
                Err(_) if room.was_full() => continue,
                Err(_) => 0,
            };
            // Reading takes time too. The next event tries again.
            if fetched.is_err() || (tokio::time::Instant::now() < end && held <= MAX_HELD) {
                let map = self.keep(team, &url, fetched).await?;
                held += map.as_ref().map_or(0, |map| map.size());
                maps.insert(url, map);
            }
            room.leave(size);
        }
        let taken = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        waited.fetch_add(taken, Ordering::Relaxed);
        Ok((maps, open))
    }

    async fn known(
        &self,
        team: TeamId,
        names: &HashSet<String>,
    ) -> Result<HashMap<String, Known>, ApiError> {
        let names: Vec<&String> = names.iter().collect();
        let rows = sqlx::query(
            "SELECT ref, file_key, size, content_hash IS NOT NULL AS is_ready, failure_reason, \
                 is_fetched, \
                 updated_at < now() - interval '1 day' AS is_due, \
                 last_used < now() - interval '1 day' AS is_old \
             FROM error_symbol_sets WHERE team_id = $1 AND ref = ANY($2)",
        )
        .bind(team)
        .bind(&names)
        .fetch_all(&self.context.postgres)
        .await?;
        let mut known = HashMap::new();
        let mut old = vec![];
        for row in rows {
            let name: String = row.try_get("ref")?;
            if row.try_get("is_old")? {
                old.push(name.clone());
            }
            let set = Known {
                file_key: row.try_get("file_key")?,
                size: row.try_get("size")?,
                is_ready: row.try_get("is_ready")?,
                failure: row.try_get("failure_reason")?,
                is_due: row.try_get("is_due")?,
                is_fetched: row.try_get("is_fetched")?,
            };
            known.insert(name, set);
        }
        if !old.is_empty() {
            sqlx::query(
                "UPDATE error_symbol_sets SET last_used = now() \
                 WHERE team_id = $1 AND ref = ANY($2)",
            )
            .bind(team)
            .bind(old)
            .execute(&self.context.postgres)
            .await?;
        }
        Ok(known)
    }

    /// `None`: it would take long.
    async fn map(
        &self,
        team: TeamId,
        key: &str,
        known: &Known,
        may_take_long: bool,
    ) -> Result<Option<Loaded>, ApiError> {
        if let Some(map) = self.maps.get(key).await {
            return Ok(Some(map));
        }
        if let Some(map) = self.quick(key).await? {
            let map = Ok(Arc::new(map));
            self.maps.insert(key.to_owned(), map.clone()).await;
            return Ok(Some(map));
        }
        let waited = self.waited.get_with(team, Arc::default);
        if known.is_fetched && waited.load(Ordering::Relaxed) > MAX_WAIT {
            return Ok(Some(Err(missing("Reading the source maps took too long"))));
        }
        if !may_take_long {
            return Ok(None);
        }
        let start = tokio::time::Instant::now();
        let map = self.stored(key, known.size).await?;
        if known.is_fetched {
            let taken = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
            waited.fetch_add(taken, Ordering::Relaxed);
        }
        self.maps.insert(key.to_owned(), map.clone()).await;
        Ok(Some(map))
    }

    async fn stored(&self, key: &str, size: i64) -> Result<Loaded, ApiError> {
        let data = self.context.blobs.get(key, 0..size.max(0) as u64).await;
        let data = match data {
            Ok(data) => data,
            Err(BlobError::NotFound | BlobError::InvalidKey) => {
                return Ok(Err(missing("The uploaded file is gone")));
            }
            Err(error) => return Err(ApiError::Unavailable(error.to_string())),
        };
        let map = self.read(data).await;
        if let Ok(map) = &map {
            self.keep_quick(key, map).await;
        }
        // One that fails can take a minute for which all projects wait. It is tried again
        // after a day, as there may be more memory then.
        let failure = map.as_ref().err().map(|missing| &missing.reason);
        sqlx::query(
            "UPDATE error_symbol_sets SET failure_reason = $2, updated_at = now() \
             WHERE file_key = $1 AND (failure_reason IS NOT NULL OR $2 IS NOT NULL)",
        )
        .bind(key)
        .bind(failure)
        .execute(&self.context.postgres)
        .await?;
        Ok(map)
    }

    async fn quick(&self, key: &str) -> Result<Option<Map>, ApiError> {
        let key = format!("{key}{QUICK}");
        let data = async {
            let size = self.context.blobs.size(&key).await?;
            self.context.blobs.get(&key, 0..size).await
        };
        let data = match data.await {
            Ok(data) => data,
            Err(BlobError::NotFound | BlobError::InvalidKey) => return Ok(None),
            Err(error) => return Err(ApiError::Unavailable(error.to_string())),
        };
        let map = tokio::task::spawn_blocking(move || Map::read_quick(&data)).await;
        map.map_err(ApiError::internal)
    }

    /// Without it everything works, but slower.
    async fn keep_quick(&self, key: &str, map: &Arc<Map>) {
        let map = map.clone();
        let packed = tokio::task::spawn_blocking(move || map.pack_quick()).await;
        let stored = match packed {
            Ok(Some(Ok(packed))) => {
                let key = format!("{key}{QUICK}");
                let put = self.context.blobs.put(&key, packed.into()).await;
                put.map_err(|error| error.to_string())
            }
            Ok(None) => Ok(()),
            Ok(Some(Err(error))) => Err(error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        if let Err(error) = stored {
            tracing::warn!(error, "a source map has to be read again each time");
        }
    }

    async fn read(&self, data: Bytes) -> Loaded {
        let _turn = self.reading.acquire().await;
        Map::read(data).await.map(Arc::new).map_err(missing)
    }

    /// Stores what was found at an address, also that there was nothing.
    async fn keep(
        &self,
        team: TeamId,
        url: &str,
        fetched: Result<crate::fetch::Script, Missing>,
    ) -> Result<Loaded, ApiError> {
        let packed = match fetched {
            Ok(script) => {
                let hash = hex(&Sha512::digest(&script.map));
                let pack = move || pack(&script.text, &script.map);
                let packed = tokio::task::spawn_blocking(pack).await;
                let packed = packed.map_err(ApiError::internal)?;
                Ok((packed.map_err(ApiError::internal)?, hash))
            }
            Err(missing) => Err(missing),
        };
        let result = match packed {
            Ok((data, hash)) => {
                let data = Bytes::from(data);
                match self.read(data.clone()).await {
                    Ok(map) => Ok((map, data, hash)),
                    Err(missing) => Err(missing),
                }
            }
            Err(missing) => Err(missing),
        };
        let mut file = None;
        if let Ok((map, data, hash)) = &result {
            let key = new_key();
            let put = self.context.blobs.put(&key, data.clone()).await;
            put.map_err(|error| ApiError::Unavailable(error.to_string()))?;
            self.keep_quick(&key, map).await;
            file = Some((key, data.len() as i64, hash));
        }
        let failure = result.as_ref().err().map(|missing| &missing.reason);
        // An upload that came in the meantime stays.
        sqlx::query(
            "INSERT INTO error_symbol_sets \
                 (team_id, ref, file_key, size, content_hash, failure_reason, is_fetched) \
             VALUES ($1, $2, $3, $4, $5, $6, true) \
             ON CONFLICT (team_id, ref) DO UPDATE SET file_key = excluded.file_key, \
                 size = excluded.size, content_hash = excluded.content_hash, \
                 failure_reason = excluded.failure_reason, updated_at = now() \
             WHERE error_symbol_sets.is_fetched",
        )
        .bind(team)
        .bind(url)
        .bind(file.as_ref().map(|(key, ..)| key))
        .bind(file.as_ref().map_or(0, |(_, size, _)| *size))
        .bind(file.as_ref().map(|(.., hash)| hash))
        .bind(failure)
        .execute(&self.context.postgres)
        .await?;
        Ok(result.map(|(map, ..)| map))
    }
}

pub fn missing(reason: &str) -> Missing {
    Missing {
        reason: reason.to_owned(),
        may_be_plain: false,
    }
}

/// The map of a script, the uploaded one first.
pub fn choose<'a>(maps: &'a Maps, script: &ScriptRef) -> Result<&'a Map, Missing> {
    let by = |name: &Option<String>| maps.get(name.as_ref()?);
    let (chunk, url) = (by(&script.chunk_id), by(&script.url));
    if let Some(Ok(map)) = chunk.or(url) {
        return Ok(map);
    }
    if let Some(Ok(map)) = url {
        return Ok(map);
    }
    if let Some(Err(missing)) = chunk.or(url) {
        return Err(missing.clone());
    }
    match &script.chunk_id {
        Some(id) => Err(missing(&format!("No symbols were uploaded for {id}"))),
        None => Err(missing("The script did not answer in time")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SCRIPT: &str = "function vendor(){} function app(){}";
    const MAP: &str = r#"{"version":3,"file":"bundle.js","sources":["vendor.js","app.js"],
        "sourcesContent":["export function vendor() {}","export function app() {}"],
        "names":[],"mappings":"AAAA,UCAA","ignoreList":[0]}"#;

    #[tokio::test]
    async fn a_place_is_found_with_its_code() {
        let map = Map::read(pack(SCRIPT, MAP).unwrap().into()).await.unwrap();
        let vendor = map.find(1, 10).unwrap();
        assert_eq!(vendor.source.as_deref(), Some("vendor.js"));
        assert!(vendor.is_ignored);
        let app = map.find(1, 11).unwrap();
        assert_eq!((app.line, app.column), (1, 1));
        assert_eq!(app.source.as_deref(), Some("app.js"));
        assert!(!app.is_ignored);
        assert_eq!(app.context.unwrap().line.line, "export function app() {}");
        assert!(map.find(5, 1).is_none());
    }

    #[tokio::test]
    async fn damaged_files() {
        let good = pack(SCRIPT, MAP).unwrap();
        for end in 0..good.len() {
            let short = Bytes::copy_from_slice(&good[..end]);
            assert!(Map::read(short).await.is_err());
        }
        assert!(
            Map::read(pack(SCRIPT, "<html>").unwrap().into())
                .await
                .is_err()
        );
        // Nothing is in it, so nothing is found.
        let empty = Map::read(pack(SCRIPT, "{}").unwrap().into()).await.unwrap();
        assert!(empty.find(1, 1).is_none());
        assert!(Map::read(pack(SCRIPT, "").unwrap().into()).await.is_err());
        // Packed 100 MB of zeros.
        let bomb = pack("", &"0".repeat(100 << 20)).unwrap();
        assert!(bomb.len() < 100_000);
        assert_eq!(
            unpack(&bomb, MAX_UNPACKED).unwrap_err(),
            "The source map is too large"
        );
    }

    #[tokio::test]
    async fn what_was_read_is_kept() {
        let map = Map::read(pack(SCRIPT, MAP).unwrap().into()).await.unwrap();
        let packed = map.pack_quick().unwrap().unwrap();
        let again = Map::read_quick(&packed).unwrap();
        assert!(again.find(1, 10).unwrap().is_ignored);
        let app = again.find(1, 11).unwrap();
        assert_eq!(app.source.as_deref(), Some("app.js"));
        for end in 0..packed.len() {
            assert!(Map::read_quick(&packed[..end]).is_none(), "{end}");
        }
        let other = zstd::encode_all(&b"\x01\x02\0\0\0\0\0\0\0[]another version"[..], 1).unwrap();
        assert!(Map::read_quick(&other).is_none());
    }

    #[tokio::test]
    async fn a_mapping_of_android_is_kept() {
        let text = "com.shop.Cart -> a.b:\n    1:1:void pay():7:7 -> c\n";
        let packed = pack_as(PROGUARD, text.as_bytes()).unwrap();
        let map = Map::read(packed.into()).await.unwrap();
        let packed = map.pack_quick().unwrap().unwrap();
        let again = Map::read_quick(&packed).unwrap();
        let places = again.find_in_java("a.b", "c", 1, None);
        assert_eq!(places, map.find_in_java("a.b", "c", 1, None));
        assert_eq!((&*places[0].class, places[0].line), ("com.shop.Cart", 7));
    }

    /// Each of these numbers once took a copy of the name.
    #[test]
    fn a_name_that_is_ignored_millions_of_times() {
        let map = json!({"sources": ["x".repeat(10 << 20)], "ignoreList": vec![0; 2_000_000]});
        let start = std::time::Instant::now();
        assert_eq!(ignored(&map.to_string()).len(), 1);
        assert!(start.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn code_at_the_edges() {
        let around = |text: &str, line| Starts::default().around(text, line);
        let text = (1..=40).map(|n| format!("{n}\n")).collect::<String>();
        let first = around(&text, 0).unwrap();
        assert!(first.before.is_empty());
        assert_eq!((first.line.number, first.after.len()), (1, 15));
        let last = around(&text, 39).unwrap();
        assert_eq!((last.before.len(), last.line.number), (15, 40));
        assert!(last.after.is_empty());
        assert!(around(&text, 40).is_none());
        assert!(around(&text, 400).is_none());
        // Lines longer than a step, at the end too, and many short ones.
        let long = "x".repeat(3 * STEP);
        let text = format!("a\r\n{long}\nb\n{}c\n{long}", "\n".repeat(5 * STEP));
        let lines: Vec<&str> = text.lines().collect();
        let starts = Starts::default();
        for line in [
            0,
            1,
            2,
            3,
            17,
            STEP,
            2 * STEP + 1,
            lines.len() - 2,
            lines.len() - 1,
        ] {
            let found = starts.around(&text, line).unwrap();
            let first = line.saturating_sub(CONTEXT_LINES);
            let last = (line + CONTEXT_LINES + 1).min(lines.len());
            let expected: Vec<_> = (first..last)
                .map(|n| Line::new(n as u32 + 1, lines[n]))
                .collect();
            let all = [found.before, vec![found.line], found.after].concat();
            assert_eq!(all, expected, "{line}");
        }
        assert!(starts.around(&text, lines.len()).is_none());
    }
}
