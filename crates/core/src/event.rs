//! Records of the durable log, written by capture and read by the consumers.
//!
//! A record starts with a version byte. Later versions must keep reading older
//! records, because an upgrade can find unread ones in the log.

use std::net::IpAddr;

use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::persons::Properties;

const VERSION: u8 = 1;

/// One record in [`Stream::Events`](crate::log::Stream::Events).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturedEvent {
    /// Checked for its form only. Whether a team has it is known at ingestion.
    pub token: String,
    /// From the client, or made at capture.
    pub uuid: Uuid,
    /// Whole. Ingestion cuts it at 200 UTF-16 units.
    pub event: String,
    /// Without NUL, and at most 200 characters.
    pub distinct_id: String,
    /// Corrected for clock skew and limited as in PostHog. Never changed later,
    /// because it is part of the event key.
    pub timestamp: DateTime<Utc>,
    pub received_at: DateTime<Utc>,
    /// Client clock at the time of sending.
    pub sent_at: Option<DateTime<Utc>>,
    /// Address of the client. The team's settings decide if it is stored.
    pub ip: Option<IpAddr>,
    pub historical_migration: bool,
    /// Capture turned person processing off, for example for a placeholder id. Not
    /// written into the properties, because those are forwarded and stored.
    #[serde(default)]
    pub skip_person_processing: bool,
    /// The JSON object as the client sent it, with root `$set` and `$set_once`
    /// merged in, and what capture v1 sends outside of it put back. Read it with
    /// [`read_properties`], since `serde_json` refuses some of what clients send.
    pub properties: Box<RawValue>,
}

impl CapturedEvent {
    /// The name of a notice: capture has refused something, and the project should know.
    /// It goes through the log like an event and becomes an ingestion warning, since
    /// capture works without the databases.
    pub const REFUSED: &'static str = "$$refused_by_capture";

    /// `event` is the name of what was refused, or empty for a whole request.
    pub fn refused(token: &str, now: DateTime<Utc>, reason: &str, event: &str, text: &str) -> Self {
        let cut = |text: &str| text.chars().take(200).collect::<String>().replace('\0', "");
        let properties =
            serde_json::json!({"reason": reason, "event": cut(event), "text": cut(text)});
        Self {
            token: token.to_owned(),
            uuid: Uuid::new_v4(),
            event: Self::REFUSED.into(),
            distinct_id: "capture".into(),
            timestamp: now,
            received_at: now,
            sent_at: None,
            ip: None,
            historical_migration: false,
            skip_person_processing: true,
            properties: serde_json::value::to_raw_value(&properties)
                .unwrap_or_else(|_| RawValue::NULL.to_owned()),
        }
    }
}

/// One record in [`Stream::Replay`](crate::log::Stream::Replay): one request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturedReplay {
    pub token: String,
    /// Uuid of the first event. The same upload sent twice has the same one.
    pub uuid: Uuid,
    pub distinct_id: String,
    /// Lower case if it is a uuid.
    pub session_id: String,
    pub window_id: String,
    pub received_at: DateTime<Utc>,
    pub sent_at: Option<DateTime<Utc>>,
    /// `web` or `mobile`.
    pub snapshot_source: String,
    pub library: String,
    /// `$snapshot_host`.
    #[serde(default)]
    pub host: Option<String>,
    /// JSON array of rrweb events, unchanged. Strings may hold binary data, one
    /// byte per character, including NUL.
    pub items: Box<RawValue>,
}

/// Containers nested deeper than this become null.
const MAX_DEPTH: usize = 100;

/// Reads a JSON object that clients sent. Never fails: what `serde_json` cannot hold
/// is replaced, so that every consumer sees the same. Numbers that are too large
/// become null, half surrogate pairs U+FFFD, and too deep values null. Anything other
/// than an object is empty.
pub fn read_properties(json: &RawValue) -> Properties {
    serde_json::from_str(json.get())
        .or_else(|_| serde_json::from_str(&repair(json.get())))
        .unwrap_or_default()
}

/// `json` has valid syntax.
fn repair(json: &str) -> String {
    let bytes = json.as_bytes();
    let mut out = String::with_capacity(json.len());
    let (mut at, mut depth) = (0, 0_usize);
    while at < bytes.len() {
        let start = at;
        match bytes[at] {
            b'"' => {
                at = string_end(bytes, at);
                if depth <= MAX_DEPTH {
                    push_string(&mut out, &json[start..at]);
                }
                continue;
            }
            b'{' | b'[' => {
                depth += 1;
                if depth == MAX_DEPTH + 1 {
                    out.push_str("null");
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                if depth >= MAX_DEPTH {
                    at += 1;
                    continue;
                }
            }
            b'-' | b'0'..=b'9' => {
                let part = |byte: &u8| b"+-.eE0123456789".contains(byte);
                at += bytes[at..].iter().take_while(|byte| part(byte)).count();
                if depth <= MAX_DEPTH {
                    let number = &json[start..at];
                    let finite = number.parse::<f64>().is_ok_and(f64::is_finite);
                    out.push_str(if finite { number } else { "null" });
                }
                continue;
            }
            _ => {}
        }
        // Outside strings everything is ASCII.
        at += 1;
        if depth <= MAX_DEPTH {
            out.push_str(&json[start..at]);
        }
    }
    out
}

/// Index after the closing quote of the string that starts at `at`.
fn string_end(bytes: &[u8], mut at: usize) -> usize {
    at += 1;
    while at < bytes.len() && bytes[at] != b'"' {
        at += if bytes[at] == b'\\' { 2 } else { 1 };
    }
    (at + 1).min(bytes.len())
}

fn push_string(out: &mut String, mut string: &str) {
    let unit = |text: &str| {
        let hex = text.strip_prefix("\\u")?.get(..4)?;
        u16::from_str_radix(hex, 16).ok()
    };
    while let Some(escape) = string.find('\\') {
        out.push_str(&string[..escape]);
        string = &string[escape..];
        let length = match unit(string) {
            Some(0xD800..=0xDBFF) => match string.get(6..).and_then(unit) {
                Some(0xDC00..=0xDFFF) => 12,
                _ => 0,
            },
            Some(0xDC00..=0xDFFF) => 0,
            Some(_) => 6,
            None => 2,
        };
        if length == 0 {
            out.push_str("\\ufffd");
            string = &string[6..];
        } else {
            out.push_str(&string[..length]);
            string = &string[length..];
        }
    }
    out.push_str(string);
}

#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error("record is empty")]
    Empty,
    #[error("record has unknown version {0}")]
    UnknownVersion(u8),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub trait LogRecord: Serialize + DeserializeOwned {
    fn encode(&self) -> Result<Bytes, RecordError> {
        let mut out = vec![VERSION];
        serde_json::to_writer(&mut out, self)?;
        Ok(out.into())
    }

    fn decode(record: &[u8]) -> Result<Self, RecordError> {
        match record {
            [] => Err(RecordError::Empty),
            [VERSION, json @ ..] => Ok(serde_json::from_slice(json)?),
            [version, ..] => Err(RecordError::UnknownVersion(*version)),
        }
    }
}

impl LogRecord for CapturedEvent {}
impl LogRecord for CapturedReplay {}

/// JSON for Postgres, which has no NUL. Names and values of events can have some.
pub fn without_nul(value: Value) -> Value {
    let clean = |text: String| match text.contains('\0') {
        true => text.replace('\0', "\u{fffd}"),
        false => text,
    };
    match value {
        Value::String(text) => Value::String(clean(text)),
        Value::Array(items) => items.into_iter().map(without_nul).collect(),
        Value::Object(items) => {
            let items = items.into_iter();
            let items = items.map(|(name, item)| (clean(name), without_nul(item)));
            Value::Object(items.collect())
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nul_is_replaced_everywhere() {
        let value = json!({"a\0": ["b\0c", {"d": "\0"}], "n": 1, "x": null});
        let expected = json!({"a\u{fffd}": ["b\u{fffd}c", {"d": "\u{fffd}"}], "n": 1, "x": null});
        assert_eq!(without_nul(value), expected);
    }
    use proptest::prelude::*;
    use serde_json::json;

    /// Needs the feature `float_roundtrip` of serde_json.
    #[test]
    fn numbers_are_not_rounded() {
        let json = r#"{"a":97.82000000000001,"b":0.1,"c":31.025751740752998}"#;
        let raw = RawValue::from_string(json.into()).unwrap();
        assert_eq!(serde_json::to_string(&read_properties(&raw)).unwrap(), json);
    }

    #[test]
    fn properties_survive_byte_for_byte() {
        // Large numbers, NUL, binary text, key order and duplicate keys.
        let json =
            r#"{"b":12345678901234567890.10,"a":"\u0000\u001f\u008b","b":1e400,"s":"\ud83d"}"#;
        let event = CapturedEvent {
            token: "phc_test".into(),
            uuid: Uuid::nil(),
            event: "e".into(),
            distinct_id: "d".into(),
            timestamp: DateTime::from_timestamp_micros(1_750_000_000_123_456).unwrap(),
            received_at: DateTime::UNIX_EPOCH,
            sent_at: None,
            ip: Some([203, 0, 113, 7].into()),
            historical_migration: false,
            skip_person_processing: false,
            properties: RawValue::from_string(json.into()).unwrap(),
        };
        let decoded = CapturedEvent::decode(&event.encode().unwrap()).unwrap();
        assert_eq!(decoded.properties.get(), json);
        assert_eq!(decoded.timestamp, event.timestamp, "to the microsecond");
        assert_eq!(decoded.ip, event.ip);
    }

    fn read(json: &str) -> serde_json::Value {
        let raw = RawValue::from_string(json.into()).unwrap();
        read_properties(&raw).into()
    }

    #[test]
    fn any_properties_can_be_read() {
        let json = r#"{"big":1e400, "neg":[-1e999,2], "half":"a\ud83d", "low\udc00":"\ud83dx\n",
            "ok":"\ud83d\ude00\\\"\\ud83d", "n":-1.5e3, "é":"é", "t":true}"#;
        let expected = json!({"big": null, "neg": [null, 2], "half": "a\u{fffd}",
            "low\u{fffd}": "\u{fffd}x\n", "ok": "😀\\\"\\ud83d", "n": -1500.0, "é": "é", "t": true});
        assert_eq!(read(json), expected);
        for depth in [99, 100, 101, 5000] {
            let nested = "[".repeat(depth) + &"]".repeat(depth);
            let object = "{\"a\":".repeat(depth) + "1e400" + &"}".repeat(depth);
            let found = read(&format!(r#"{{"x":{nested},"y":{object},"z":1}}"#));
            assert_eq!(found["z"], 1, "depth {depth}");
            assert!(found["x"].is_array() && found["y"].is_object());
        }
        assert_eq!(read("[1]"), json!({}));
    }

    proptest! {
        #[test]
        fn repairing_good_json_changes_nothing(text in ".*", number: f64, key in ".*") {
            let number = if number.is_finite() { number } else { 0.0 };
            let json = json!({key: [text, number, {"a": null}], "b": -7}).to_string();
            prop_assert_eq!(repair(&json), json);
        }
    }

    #[test]
    fn unreadable_records_are_errors() {
        let decode = CapturedReplay::decode;
        assert!(matches!(decode(b""), Err(RecordError::Empty)));
        assert!(matches!(
            decode(b"\x09{}"),
            Err(RecordError::UnknownVersion(9))
        ));
        assert!(matches!(decode(b"\x01{"), Err(RecordError::Json(_))));
    }
}
