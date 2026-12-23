//! Source maps: uploaded by `posthog-cli`, or loaded from where the script is. And what
//! apps for phones have in their place.

use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::sync::Arc;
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
use symbolic::sourcemapcache::{
    ScopeLookupResult, SourceMapCache, SourceMapCacheWriter, SourcePosition,
};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::fetch::Fetcher;
use crate::stack::{self, Line, Place, ScriptRef, clean, hex};

/// Of the script and its map together. Working on one needs several times as much.
const MAX_UNPACKED: usize = 80 << 20;
/// Lines of code before and after the place.
const CONTEXT_LINES: usize = 15;
/// For all scripts of a batch, as events wait for it.
const FETCH_TIME: Duration = Duration::from_secs(10);
const FETCHES: usize = 8;
/// Of `posthog-cli`: name, version, kind, compression.
const MAGIC: &[u8] = b"posthog_error_tracking";
const SOURCE_AND_MAP: u32 = 2;
pub(crate) const HERMES_MAP: u32 = 3;
pub(crate) const PROGUARD: u32 = 4;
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

/// The kind and what is in it.
fn unpack(data: &[u8]) -> Result<(u32, Vec<u8>), &'static str> {
    let data = data
        .strip_prefix(MAGIC)
        .ok_or("The uploaded file is not from posthog-cli")?;
    let number = |at: usize| {
        let bytes = data.get(at..at + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let (version, kind) = (number(0).ok_or(DAMAGED)?, number(4).ok_or(DAMAGED)?);
    if ![SOURCE_AND_MAP, HERMES_MAP, PROGUARD].contains(&kind) {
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
        let mut decoder = decoder.take(MAX_UNPACKED as u64 + 1);
        decoder.read_to_end(&mut plain).map_err(|_| DAMAGED)?;
    } else {
        plain.extend_from_slice(data);
    }
    if plain.len() > MAX_UNPACKED {
        return Err("The source map is too large");
    }
    Ok((kind, plain))
}

fn script_and_map(plain: &[u8]) -> Result<(String, String), &'static str> {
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
    },
    /// Of React Native.
    Hermes { map: HermesMap, size: usize },
    /// Of Android.
    Proguard { data: Vec<u8> },
}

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
    #[serde(default, rename = "ignoreList")]
    new: Vec<usize>,
    #[serde(default, rename = "x_google_ignoreList")]
    old: Vec<usize>,
    #[serde(default)]
    sources: Vec<Option<String>>,
}

impl Map {
    pub fn read(data: &[u8]) -> Result<Self, &'static str> {
        let (kind, plain) = unpack(data)?;
        match kind {
            HERMES_MAP => Self::hermes(&plain),
            PROGUARD => Self::proguard(&plain),
            _ => {
                let (script, map) = script_and_map(&plain)?;
                Self::script(&script, &map)
            }
        }
    }

    /// The memory that it takes, more or less.
    fn size(&self) -> usize {
        match self {
            Self::Script { data, .. } | Self::Proguard { data } => data.len(),
            Self::Hermes { size, .. } => *size,
        }
    }

    fn hermes(text: &[u8]) -> Result<Self, &'static str> {
        #[derive(Deserialize)]
        struct Marks {
            x_hermes_function_offsets: Option<serde::de::IgnoredAny>,
        }
        const WRONG: &str = "The Hermes source map cannot be read";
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
        let size = text.len();
        Ok(Self::Hermes { map, size })
    }

    fn proguard(text: &[u8]) -> Result<Self, &'static str> {
        const WRONG: &str = "The ProGuard mapping cannot be read";
        let mapping = proguard::ProguardMapping::new(text);
        if !mapping.is_valid() {
            return Err(WRONG);
        }
        let mut data = vec![];
        proguard::ProguardCache::write(&mapping, &mut data).map_err(|_| WRONG)?;
        proguard::ProguardCache::parse(&data).map_err(|_| WRONG)?;
        data.shrink_to_fit();
        Ok(Self::Proguard { data })
    }

    fn script(script: &str, map: &str) -> Result<Self, &'static str> {
        const WRONG: &str = "The source map cannot be read";
        let writer = SourceMapCacheWriter::new(script, map).map_err(|_| WRONG)?;
        let mut data = vec![];
        writer.serialize(&mut data).map_err(|_| WRONG)?;
        SourceMapCache::parse(&data).map_err(|_| WRONG)?;
        let mut ignored = HashSet::new();
        if (map.contains("\"ignoreList\"") || map.contains("\"x_google_ignoreList\""))
            && let Ok(list) = serde_json::from_str::<Ignored>(map)
        {
            let all = list.new.iter().chain(&list.old);
            let names = all.filter_map(|index| list.sources.get(*index)?.clone());
            ignored.extend(names);
        }
        Ok(Self::Script { data, ignored })
    }

    /// Of a position in the code that Hermes made. It counts from 0.
    pub fn find_in_hermes(&self, position: u32) -> Option<Place> {
        let Self::Hermes { map, .. } = self else {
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
            source: token.get_source().map(clean),
            function: function.map(clean),
            context: source.and_then(|source| around(source, line as usize)),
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
            class: clean(place.class()),
            method: clean(place.method()),
            file: place.file().map(clean),
            line: u32::try_from(place.line()).unwrap_or(0),
        });
        places.collect()
    }

    pub fn java_class(&self, class: &str) -> Option<String> {
        let Self::Proguard { data } = self else {
            return None;
        };
        let cache = proguard::ProguardCache::parse(data).ok()?;
        cache.remap_class(class).map(clean)
    }

    /// Of a place in the script. Numbers from 1.
    pub fn find(&self, line: u32, column: u32) -> Option<Place> {
        let Self::Script { data, ignored } = self else {
            return None;
        };
        let cache = SourceMapCache::parse(data).ok()?;
        let position = SourcePosition::new(line.saturating_sub(1), column.saturating_sub(1));
        let found = cache.lookup(position)?;
        let function = match found.scope() {
            ScopeLookupResult::NamedScope(name) => Some(clean(name)),
            ScopeLookupResult::AnonymousScope => Some("<anonymous>".to_owned()),
            ScopeLookupResult::Unknown => None,
        };
        let file = found.file();
        let name = file.as_ref().and_then(|file| file.name());
        let context = file.as_ref().and_then(|file| file.source());
        let context = context.and_then(|source| around(source, found.line() as usize));
        Some(Place {
            line: found.line() + 1,
            column: found.column() + 1,
            is_ignored: name.is_some_and(|name| ignored.contains(name)),
            source: name.map(clean),
            function,
            context,
        })
    }
}

/// `line` from 0.
fn around(source: &str, line: usize) -> Option<stack::Context> {
    let first = line.saturating_sub(CONTEXT_LINES);
    let lines = source.lines().enumerate().skip(first);
    let mut lines = lines
        .take(line - first + 1 + CONTEXT_LINES)
        .map(|(at, text)| Line::new(u32::try_from(at + 1).unwrap_or(u32::MAX), text))
        .collect::<Vec<_>>();
    if lines.len() <= line - first {
        return None;
    }
    let after = lines.split_off(line - first + 1);
    let line = lines.pop()?;
    let before = lines;
    Some(stack::Context {
        before,
        line,
        after,
    })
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
}

pub struct Symbols {
    context: Context,
    /// By their key in the file store, which always means the same file.
    maps: moka::future::Cache<String, Loaded>,
    /// Large maps need much memory while they are read.
    reading: Semaphore,
    fetcher: Fetcher,
}

impl Symbols {
    pub fn new(context: Context) -> Self {
        let maps = moka::future::Cache::builder()
            .max_capacity(context.config.cache_bytes / 8)
            .weigher(|key: &String, map: &Loaded| {
                let size = map.as_ref().map_or(0, |map| map.size()) + key.len() + 200;
                u32::try_from(size).unwrap_or(u32::MAX)
            })
            .time_to_idle(Duration::from_secs(30 * 60))
            .build();
        Self {
            fetcher: Fetcher::new(&context.config.network()),
            context,
            maps,
            reading: Semaphore::new(1),
        }
    }

    /// The maps for these scripts. An error means that Postgres or the files do not
    /// answer, and that it should be tried again.
    pub async fn load(&self, team: TeamId, scripts: &[ScriptRef]) -> Result<Maps, ApiError> {
        let mut names = HashSet::new();
        for script in scripts {
            names.extend(script.chunk_id.clone());
            names.extend(script.url.clone());
        }
        if names.is_empty() {
            return Ok(Maps::new());
        }
        let known = self.known(team, &names).await?;
        let mut maps = Maps::new();
        for (name, known) in &known {
            if let (Some(key), true) = (&known.file_key, known.is_ready) {
                maps.insert(name.clone(), self.map(key, known.size).await?);
            } else if let Some(reason) = known.failure.clone().filter(|_| !known.is_due) {
                let may_be_plain = true;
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
        let mut wanted: Vec<String> = vec![];
        for script in scripts {
            let has_chunk = script
                .chunk_id
                .as_ref()
                .is_some_and(|id| maps.contains_key(id));
            if let Some(url) = &script.url
                && !has_chunk
                && !maps.contains_key(url)
                && !wanted.contains(url)
            {
                wanted.push(url.clone());
            }
        }
        let end = tokio::time::Instant::now() + FETCH_TIME;
        let fetched = futures::stream::iter(wanted).map(|url| async move {
            let fetched = tokio::time::timeout_at(end, self.fetcher.script(&url)).await;
            (url, fetched)
        });
        let mut fetched = std::pin::pin!(fetched.buffer_unordered(FETCHES));
        while let Some((url, fetched)) = fetched.next().await {
            // Without an answer in time it is tried again with the next event.
            let Ok(fetched) = fetched else { continue };
            let map = self.keep(team, &url, fetched).await?;
            maps.insert(url, map);
        }
        Ok(maps)
    }

    async fn known(
        &self,
        team: TeamId,
        names: &HashSet<String>,
    ) -> Result<HashMap<String, Known>, ApiError> {
        let names: Vec<&String> = names.iter().collect();
        let rows = sqlx::query(
            "SELECT ref, file_key, size, content_hash IS NOT NULL AS is_ready, failure_reason, \
                 is_fetched AND updated_at < now() - interval '1 day' AS is_due, \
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

    async fn map(&self, key: &str, size: i64) -> Result<Loaded, ApiError> {
        if let Some(map) = self.maps.get(key).await {
            return Ok(map);
        }
        let data = self.context.blobs.get(key, 0..size.max(0) as u64).await;
        let data = match data {
            Ok(data) => data,
            Err(BlobError::NotFound | BlobError::InvalidKey) => {
                return Ok(Err(missing("The uploaded file is gone")));
            }
            Err(error) => return Err(ApiError::Unavailable(error.to_string())),
        };
        let map = self.read(data).await;
        self.maps.insert(key.to_owned(), map.clone()).await;
        Ok(map)
    }

    async fn read(&self, data: Bytes) -> Loaded {
        let _turn = self.reading.acquire().await;
        // A panic in the parser is one bad file, not the end of ingestion.
        let map = tokio::task::spawn_blocking(move || Map::read(&data)).await;
        let map = map.unwrap_or(Err("The uploaded file cannot be read"));
        map.map(Arc::new).map_err(missing)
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
        if let Ok((_, data, hash)) = &result {
            let key = new_key();
            let put = self.context.blobs.put(&key, data.clone()).await;
            put.map_err(|error| ApiError::Unavailable(error.to_string()))?;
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

fn missing(reason: &str) -> Missing {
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
        Some(id) => Err(missing(&format!(
            "No symbols were uploaded for {id}"
        ))),
        None => Err(missing("The script did not answer in time")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "function vendor(){} function app(){}";
    const MAP: &str = r#"{"version":3,"file":"bundle.js","sources":["vendor.js","app.js"],
        "sourcesContent":["export function vendor() {}","export function app() {}"],
        "names":[],"mappings":"AAAA,UCAA","ignoreList":[0]}"#;

    #[test]
    fn a_place_is_found_with_its_code() {
        let map = Map::read(&pack(SCRIPT, MAP).unwrap()).unwrap();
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

    #[test]
    fn damaged_files() {
        let good = pack(SCRIPT, MAP).unwrap();
        for end in 0..good.len() {
            assert!(Map::read(&good[..end]).is_err());
        }
        assert!(Map::read(&pack(SCRIPT, "<html>").unwrap()).is_err());
        // Nothing is in it, so nothing is found.
        let empty = Map::read(&pack(SCRIPT, "{}").unwrap()).unwrap();
        assert!(empty.find(1, 1).is_none());
        assert!(Map::read(&pack(SCRIPT, "").unwrap()).is_err());
        // Packed 100 MB of zeros.
        let bomb = pack("", &"0".repeat(100 << 20)).unwrap();
        assert!(bomb.len() < 100_000);
        assert_eq!(unpack(&bomb).unwrap_err(), "The source map is too large");
    }

    #[test]
    fn code_at_the_edges() {
        let text = (1..=40).map(|n| format!("{n}\n")).collect::<String>();
        let first = around(&text, 0).unwrap();
        assert!(first.before.is_empty());
        assert_eq!((first.line.number, first.after.len()), (1, 15));
        let last = around(&text, 39).unwrap();
        assert_eq!((last.before.len(), last.line.number), (15, 40));
        assert!(last.after.is_empty());
        assert!(around(&text, 40).is_none());
        assert!(around(&text, 400).is_none());
    }
}
