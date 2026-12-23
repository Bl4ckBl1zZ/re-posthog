//! What SDKs send to `/flags/`: bodies in all their encodings, and the runtime.

use std::collections::{HashMap, HashSet};
use std::io::Read;

use app_core::persons::MAX_ID_CHARS;
use axum::http::{HeaderMap, header};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Map, Value};
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::errors::SdkError;
use crate::evaluate::{Selection, Subject};
use crate::matching;
use crate::model::{Definitions, Runtime};

/// On the wire.
pub const MAX_BODY: usize = 2 * 1024 * 1024;
const MAX_DECOMPRESSED: usize = 4 * 1024 * 1024;
const MAX_DISTINCT_ID: usize = 200;
const MAX_ABSENT_KEYS: usize = 1000;
/// Stands for a visitor without cookies, so it is never an id before login.
pub const COOKIELESS: &str = "$posthog_cookieless";
/// Nesting beyond this cannot be useful, and is refused before it is read.
const MAX_DEPTH: usize = 100;
/// Values in the JSON. Each takes up to 64 bytes, and can be sent in 2.
const MAX_VALUES: usize = 100_000;
/// Requests that need less than this are never refused for the memory of others.
pub const SMALL: usize = 256 * 1024;
/// In KB, for the others together.
static MEMORY: Semaphore = Semaphore::const_new(MOST_MEMORY / 1024);
/// The largest request gets in when there is no other.
pub const MOST_MEMORY: usize = 64 * 1024 * 1024;

/// A part of it, until it is dropped. None for what is small.
pub type Place = Option<SemaphorePermit<'static>>;

/// None if others have the memory now.
pub fn take(bytes: usize) -> Option<Place> {
    if bytes <= SMALL {
        return Some(None);
    }
    let kilobytes = bytes.min(MOST_MEMORY) / 1024;
    let place = MEMORY.try_acquire_many(u32::try_from(kilobytes).ok()?);
    place.ok().map(Some)
}

type Groups<T> = HashMap<String, T>;

#[derive(Debug, Default, Deserialize)]
pub struct FlagsRequest {
    #[serde(alias = "$token", alias = "api_key")]
    token: Option<String>,
    #[serde(default, alias = "$distinct_id", deserialize_with = "distinct_id")]
    distinct_id: Option<String>,
    geoip_disable: Option<bool>,
    disable_flags: Option<bool>,
    #[serde(alias = "$properties")]
    person_properties: Option<Map<String, Value>>,
    #[serde(alias = "$groups")]
    groups: Option<Map<String, Value>>,
    #[serde(alias = "$group_properties")]
    group_properties: Option<Groups<Map<String, Value>>>,
    person_property_keys_known_absent: Option<Value>,
    group_property_keys_known_absent: Option<Value>,
    #[serde(alias = "$anon_distinct_id")]
    anon_distinct_id: Option<String>,
    #[serde(alias = "$device_id")]
    device_id: Option<String>,
    #[serde(alias = "flag_keys_to_evaluate")]
    flag_keys: Option<Vec<String>>,
    #[serde(alias = "evaluation_environments")]
    evaluation_contexts: Option<Vec<String>>,
    evaluation_runtime: Option<String>,
    /// About the memory it takes, in bytes.
    #[serde(skip)]
    memory: usize,
}

fn distinct_id<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(from)? {
        Value::Null => Ok(None),
        other => matching::text_or_number(other)
            .map(Some)
            .map_err(serde::de::Error::custom),
    }
}

fn invalid_json() -> SdkError {
    SdkError::Undecodable("invalid JSON".into())
}

impl FlagsRequest {
    /// `compression` is the query parameter.
    pub fn decode(
        headers: &HeaderMap,
        compression: Option<&str>,
        body: &Bytes,
    ) -> Result<Self, SdkError> {
        let content_type = headers
            .get(header::CONTENT_TYPE)
            .and_then(|kind| kind.to_str().ok());
        let content_type = content_type.unwrap_or("application/json");
        let known = matches!(compression, None | Some("gzip" | "gzip-js" | "base64"));
        let gzip = matches!(compression, Some("gzip" | "gzip-js"));
        let unsupported = |what: &str| SdkError::Undecodable(what.into());
        match content_type.split(';').next().unwrap_or_default().trim() {
            "application/json" | "text/plain" => {
                if !known {
                    return Err(unsupported("Unsupported compression type"));
                }
                let encoding = headers.get(header::CONTENT_ENCODING);
                let encoding = encoding.and_then(|encoding| encoding.to_str().ok());
                let gzip = gzip
                    || encoding.is_some_and(|encoding| encoding.contains("gzip"))
                    || body.starts_with(&[0x1f, 0x8b]);
                let unpacked = if gzip { unzip(body)? } else { body.to_vec() };
                parse(&unpacked).or_else(|error| parse(&from_base64(&unpacked).map_err(|_| error)?))
            }
            "application/x-www-form-urlencoded" => {
                let form = std::str::from_utf8(body);
                let form = form.map_err(|_| unsupported("Invalid UTF-8 in form data"))?;
                let form = String::from_utf8(percent_decode(form));
                let form = form.map_err(|_| unsupported("Failed to URL decode form data"))?;
                let data = match form.starts_with("data=") {
                    true => form.split('=').nth(1).unwrap_or_default(),
                    false => &form,
                };
                if !known {
                    return Err(unsupported("Unsupported compression type"));
                }
                if gzip {
                    return Err(unsupported(
                        "Gzip compression not supported for form-urlencoded data",
                    ));
                }
                parse(&from_base64(data.as_bytes())?)
                    .map_err(|_| unsupported("invalid JSON structure"))
            }
            _ => Err(unsupported(&format!(
                "unsupported content type: {content_type}"
            ))),
        }
    }

    /// Keep it as long as the request. Anybody can send large ones, also many at once.
    pub fn place(&self) -> Result<Place, SdkError> {
        take(self.memory).ok_or(SdkError::NotReady)
    }

    pub fn token(&self) -> Result<&str, SdkError> {
        let token = self.token.as_deref().filter(|token| !token.is_empty());
        token.ok_or(SdkError::NoToken)
    }

    pub fn flags_disabled(&self) -> bool {
        self.disable_flags == Some(true)
    }

    pub fn wants_geoip(&self) -> bool {
        self.geoip_disable != Some(true)
    }

    pub fn subject(&self) -> Result<Subject, SdkError> {
        let mut distinct_id = self.distinct_id.clone().ok_or(SdkError::NoDistinctId)?;
        if distinct_id.len() > MAX_DISTINCT_ID {
            distinct_id = distinct_id.chars().take(MAX_DISTINCT_ID).collect();
        }
        let person_properties = self.person_properties.clone().unwrap_or_default();
        let sent = |name: &str| person_properties.get(name).and_then(Value::as_str);
        let device_id = [self.device_id.as_deref(), sent("$device_id")];
        let anonymous_id = [self.anon_distinct_id.as_deref(), sent("$anon_distinct_id")];
        let owned = |id: Option<&str>| id.map(str::to_owned);
        // It is stored for every flag with continuity.
        let cut = |id: &str| id.chars().take(MAX_ID_CHARS).collect();
        let device_id = { device_id }
            .into_iter()
            .flatten()
            .find(|id| !id.is_empty());
        let anonymous_id = { anonymous_id }
            .into_iter()
            .flatten()
            .find(|id| *id != COOKIELESS);
        let mut subject = Subject {
            device_id: owned(device_id),
            anonymous_id: anonymous_id.map(cut),
            distinct_id,
            person_properties,
            groups: self.groups.clone().unwrap_or_default(),
            group_properties: self.group_properties.clone().unwrap_or_default(),
            absent_person_properties: self.absent_person_properties()?,
            absent_group_properties: self.absent_group_properties()?,
        };
        subject.complete();
        Ok(subject)
    }

    fn absent_person_properties(&self) -> Result<HashSet<String>, SdkError> {
        const FIELD: &str = "person_property_keys_known_absent";
        let Some(keys) = &self.person_property_keys_known_absent else {
            return Ok(HashSet::new());
        };
        absent_keys(
            keys,
            || format!("{FIELD} must be an array of strings"),
            || format!("{FIELD} allows at most {MAX_ABSENT_KEYS} keys"),
        )
    }

    fn absent_group_properties(&self) -> Result<Groups<HashSet<String>>, SdkError> {
        const FIELD: &str = "group_property_keys_known_absent";
        let Some(groups) = &self.group_property_keys_known_absent else {
            return Ok(HashMap::new());
        };
        let wrong_type = || format!("{FIELD} must be an object whose values are arrays of strings");
        let groups = groups
            .as_object()
            .ok_or_else(|| SdkError::BadRequest(wrong_type()))?;
        let keys = |(group, keys): (&String, &Value)| {
            let keys = absent_keys(keys, wrong_type, || {
                format!("{FIELD} allows at most {MAX_ABSENT_KEYS} keys per group type")
            })?;
            Ok((group.clone(), keys))
        };
        groups.iter().map(keys).collect()
    }

    /// The flags this request is about.
    pub fn select(
        &self,
        definitions: &Definitions,
        headers: &HeaderMap,
        only_surveys: bool,
    ) -> Selection {
        let runtime = match &self.evaluation_runtime {
            Some(runtime) => Some(Runtime::parse(runtime)),
            None => guess_runtime(headers),
        };
        let contexts = self.evaluation_contexts.as_deref().unwrap_or_default();
        let left_out = definitions.flags.iter().enumerate().filter(|(_, flag)| {
            let other_runtime = match (runtime, flag.runtime) {
                (Some(Runtime::All), _) | (_, Runtime::All) => false,
                (runtime, wanted) => runtime != Some(wanted),
            };
            let other_context = !contexts.is_empty()
                && !flag.contexts.is_empty()
                && !flag
                    .contexts
                    .iter()
                    .any(|context| contexts.contains(context));
            let no_survey = only_surveys && !flag.key.starts_with(crate::surveys::FLAG_PREFIX);
            !flag.active || other_runtime || other_context || no_survey
        });
        let keys = self.flag_keys.as_ref();
        Selection {
            left_out: left_out.map(|(index, _)| index).collect(),
            wanted: keys.map(|keys| definitions.with_dependencies(keys)),
        }
    }
}

fn absent_keys(
    keys: &Value,
    wrong_type: impl Fn() -> String,
    too_long: impl Fn() -> String,
) -> Result<HashSet<String>, SdkError> {
    let keys = keys
        .as_array()
        .ok_or_else(|| SdkError::BadRequest(wrong_type()))?;
    if keys.len() > MAX_ABSENT_KEYS {
        return Err(SdkError::BadRequest(too_long()));
    }
    let keys = keys.iter().map(|key| key.as_str().map(str::to_owned));
    keys.collect::<Option<_>>()
        .ok_or_else(|| SdkError::BadRequest(wrong_type()))
}

fn unzip(body: &[u8]) -> Result<Vec<u8>, SdkError> {
    let mut unpacked = Vec::new();
    let reader = flate2::read::MultiGzDecoder::new(body);
    let result = reader
        .take(MAX_DECOMPRESSED as u64 + 1)
        .read_to_end(&mut unpacked);
    if let Err(error) = result {
        return Err(SdkError::Undecodable(format!(
            "gzip decompression failed: {error}"
        )));
    }
    match unpacked.len() {
        size if size > MAX_DECOMPRESSED => Err(SdkError::TooLarge {
            size,
            limit: MAX_DECOMPRESSED,
        }),
        _ => Ok(unpacked),
    }
}

fn from_base64(text: &[u8]) -> Result<Vec<u8>, SdkError> {
    let mut text = percent_decode(&String::from_utf8_lossy(text));
    text.retain(|byte| *byte != b' ');
    while !text.len().is_multiple_of(4) {
        text.push(b'=');
    }
    let decoded = STANDARD.decode(text);
    decoded.map_err(|error| SdkError::Undecodable(format!("Base64 decoding error: {error}")))
}

/// `%2B` as `+`. Other text stays, also a `%` that starts nothing.
fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let digit = |index: usize| (*bytes.get(index)? as char).to_digit(16);
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = (bytes[index] == b'%').then(|| digit(index + 1).zip(digit(index + 2)));
        match escaped.flatten() {
            Some((high, low)) => {
                decoded.push((high * 16 + low) as u8);
                index += 3;
            }
            None => {
                decoded.push(bytes[index]);
                index += 1;
            }
        }
    }
    decoded
}

fn parse(body: &[u8]) -> Result<FlagsRequest, SdkError> {
    let text = String::from_utf8_lossy(body);
    let values = count_values(body);
    if values > MAX_VALUES {
        return Err(SdkError::Undecodable("too many values".into()));
    }
    // Python's json writes NaN and Infinity, which are no JSON.
    let value: Value = serde_json::from_str(&text)
        .or_else(|_| serde_json::from_str(&without_non_finite(&text)))
        .map_err(|_| invalid_json())?;
    if !crate::model::depth_within(&value, MAX_DEPTH) {
        return Err(invalid_json());
    }
    let mut request = FlagsRequest::deserialize(value).map_err(|_| invalid_json())?;
    // What was sent, and the copy that is completed.
    // Objects take much more than other values, also those with a single field.
    let objects = body
        .iter()
        .filter(|byte| **byte == b'{')
        .count()
        .min(values);
    request.memory = (2 * (body.len() + values * 64 + objects * 640)).min(MOST_MEMORY);
    Ok(request)
}

/// At least the number of values in a JSON text.
fn count_values(text: &[u8]) -> usize {
    let mut count = 1;
    let mut bytes = text.iter();
    while let Some(byte) = bytes.next() {
        match byte {
            b',' | b':' | b'[' | b'{' => count += 1,
            b'"' => {
                while let Some(byte) = bytes.next() {
                    match byte {
                        b'\\' => _ = bytes.next(),
                        b'"' => break,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    count
}

/// Replaces `NaN` and `Infinity` outside strings with null.
fn without_non_finite(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(character) = rest.chars().next() {
        if character == '"' {
            let mut escaped = false;
            let end = rest[1..].find(|next| {
                let end = next == '"' && !escaped;
                escaped = next == '\\' && !escaped;
                end
            });
            let (string, after) = rest.split_at(end.map_or(rest.len(), |end| end + 2));
            result.push_str(string);
            rest = after;
            continue;
        }
        let words = ["NaN", "Infinity", "-Infinity", "+Infinity", "-NaN", "+NaN"];
        match words.into_iter().find(|word| rest.starts_with(word)) {
            Some(word) => {
                result.push_str("null");
                rest = &rest[word.len()..];
            }
            None => {
                result.push(character);
                rest = &rest[character.len_utf8()..];
            }
        }
    }
    result
}

/// None when nothing tells: then flags for either runtime are left out.
fn guess_runtime(headers: &HeaderMap) -> Option<Runtime> {
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|agent| agent.to_str().ok());
    let by_agent = agent.and_then(runtime_of_agent);
    let browser = ["origin", "referer", "sec-fetch-mode", "sec-fetch-site"];
    let from_browser = || browser.into_iter().any(|name| headers.contains_key(name));
    by_agent.or_else(|| from_browser().then_some(Runtime::Client))
}

fn runtime_of_agent(agent: &str) -> Option<Runtime> {
    if let Some(sdk) = agent.strip_prefix("posthog-") {
        let old_ruby = sdk.strip_prefix("ruby");
        if old_ruby.is_some_and(|version| version.starts_with(|c: char| c.is_ascii_digit())) {
            return Some(Runtime::Server);
        }
        let (name, version) = sdk.split_once('/')?;
        if version.is_empty() {
            return None;
        }
        return match name {
            "js" | "android" | "ios" | "react-native" | "flutter" | "kmp" | "unity" | "godot"
            | "unreal" | "electron" => Some(Runtime::Client),
            "python" | "python-mcp" | "rs" | "rs-mcp" | "go" | "go-mcp" | "ruby" | "ruby-mcp"
            | "rails" | "php" | "laravel" | "java" | "node" | "node-mcp" | "edge" | "convex"
            | "dotnet" | "aspnetcore" | "elixir" | "server" => Some(Runtime::Server),
            _ => None,
        };
    }
    let contains = |names: &[&str]| names.iter().any(|name| agent.contains(name));
    if contains(&["Mozilla/", "Chrome/", "Safari/", "Firefox/", "Edge/"]) {
        return Some(Runtime::Client);
    }
    contains(&["python-requests/", "curl/"]).then_some(Runtime::Server)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(body: String) -> Result<FlagsRequest, SdkError> {
        FlagsRequest::decode(&HeaderMap::new(), None, &body.into())
    }

    #[test]
    fn the_memory_of_requests_is_limited() {
        let request = |values: usize, text: usize| {
            let (values, text) = (vec!["0"; values].join(","), "a,".repeat(text));
            decode(format!(
                r#"{{"token":"a","distinct_id":"b","person_properties":{{"a\"":[{values}],"b":"{text}"}}}}"#
            ))
        };
        let error = request(1_000_000, 0).unwrap_err();
        assert!(matches!(error, SdkError::Undecodable(_)), "{error}");
        assert!(request(10, 10).unwrap().place().unwrap().is_none());
        // Commas in a text are none.
        let large = request(10, 1_500_000).unwrap();
        let places: Vec<_> = std::iter::from_fn(|| large.place().ok()).collect();
        assert!((5..15).contains(&places.len()), "{}", places.len());
        assert!(request(10, 10).unwrap().place().is_ok());
        drop(places);
        assert!(large.place().unwrap().is_some());
    }
}
