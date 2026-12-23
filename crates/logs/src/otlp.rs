//! The messages of OpenTelemetry, in protobuf and in JSON. Only what we store. JSON is
//! read as its specification says: numbers may be text, ids are hex, and what is
//! unknown, null or missing is left out.

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use prost::Message;
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LogsRequest {
    #[prost(message, repeated, tag = "1")]
    #[serde(deserialize_with = "nullable")]
    pub resource_logs: Vec<ResourceLogs>,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ResourceLogs {
    #[prost(message, optional, tag = "1")]
    pub resource: Option<Resource>,
    #[prost(message, repeated, tag = "2")]
    #[serde(deserialize_with = "nullable")]
    pub scope_logs: Vec<ScopeLogs>,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ScopeLogs {
    #[prost(message, optional, tag = "1")]
    pub scope: Option<Scope>,
    #[prost(message, repeated, tag = "2")]
    #[serde(deserialize_with = "nullable")]
    pub log_records: Vec<LogRecord>,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LogRecord {
    #[prost(fixed64, tag = "1")]
    #[serde(deserialize_with = "nanos")]
    pub time_unix_nano: u64,
    #[prost(fixed64, tag = "11")]
    #[serde(deserialize_with = "nanos")]
    pub observed_time_unix_nano: u64,
    #[prost(int32, tag = "2")]
    #[serde(deserialize_with = "severity")]
    pub severity_number: i32,
    #[prost(string, tag = "3")]
    #[serde(deserialize_with = "nullable")]
    pub severity_text: String,
    #[prost(message, optional, tag = "5")]
    pub body: Option<AnyValue>,
    #[prost(message, repeated, tag = "6")]
    #[serde(deserialize_with = "nullable")]
    pub attributes: Vec<KeyValue>,
    #[prost(fixed32, tag = "8")]
    #[serde(deserialize_with = "number")]
    pub flags: u32,
    #[prost(bytes = "vec", tag = "9")]
    #[serde(deserialize_with = "hex")]
    pub trace_id: Vec<u8>,
    #[prost(bytes = "vec", tag = "10")]
    #[serde(deserialize_with = "hex")]
    pub span_id: Vec<u8>,
    #[prost(string, tag = "12")]
    #[serde(deserialize_with = "nullable")]
    pub event_name: String,
    #[prost(uint32, tag = "7")]
    #[serde(deserialize_with = "number")]
    pub dropped_attributes_count: u32,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TracesRequest {
    #[prost(message, repeated, tag = "1")]
    #[serde(deserialize_with = "nullable")]
    pub resource_spans: Vec<ResourceSpans>,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ResourceSpans {
    #[prost(message, optional, tag = "1")]
    pub resource: Option<Resource>,
    #[prost(message, repeated, tag = "2")]
    #[serde(deserialize_with = "nullable")]
    pub scope_spans: Vec<ScopeSpans>,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ScopeSpans {
    #[prost(message, optional, tag = "1")]
    pub scope: Option<Scope>,
    #[prost(message, repeated, tag = "2")]
    #[serde(deserialize_with = "nullable")]
    pub spans: Vec<Span>,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Span {
    #[prost(bytes = "vec", tag = "1")]
    #[serde(deserialize_with = "hex")]
    pub trace_id: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    #[serde(deserialize_with = "hex")]
    pub span_id: Vec<u8>,
    #[prost(string, tag = "3")]
    #[serde(deserialize_with = "nullable")]
    pub trace_state: String,
    #[prost(bytes = "vec", tag = "4")]
    #[serde(deserialize_with = "hex")]
    pub parent_span_id: Vec<u8>,
    #[prost(fixed32, tag = "16")]
    #[serde(deserialize_with = "number")]
    pub flags: u32,
    #[prost(string, tag = "5")]
    #[serde(deserialize_with = "nullable")]
    pub name: String,
    #[prost(int32, tag = "6")]
    #[serde(deserialize_with = "kind")]
    pub kind: i32,
    #[prost(fixed64, tag = "7")]
    #[serde(deserialize_with = "nanos")]
    pub start_time_unix_nano: u64,
    #[prost(fixed64, tag = "8")]
    #[serde(deserialize_with = "nanos")]
    pub end_time_unix_nano: u64,
    #[prost(message, repeated, tag = "9")]
    #[serde(deserialize_with = "nullable")]
    pub attributes: Vec<KeyValue>,
    #[prost(message, repeated, tag = "11")]
    #[serde(deserialize_with = "nullable")]
    pub events: Vec<SpanEvent>,
    #[prost(message, repeated, tag = "13")]
    #[serde(deserialize_with = "nullable")]
    pub links: Vec<Link>,
    #[prost(message, optional, tag = "15")]
    pub status: Option<Status>,
    #[prost(uint32, tag = "10")]
    #[serde(deserialize_with = "number")]
    pub dropped_attributes_count: u32,
    #[prost(uint32, tag = "12")]
    #[serde(deserialize_with = "number")]
    pub dropped_events_count: u32,
    #[prost(uint32, tag = "14")]
    #[serde(deserialize_with = "number")]
    pub dropped_links_count: u32,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SpanEvent {
    #[prost(fixed64, tag = "1")]
    #[serde(deserialize_with = "nanos")]
    pub time_unix_nano: u64,
    #[prost(string, tag = "2")]
    #[serde(deserialize_with = "nullable")]
    pub name: String,
    #[prost(message, repeated, tag = "3")]
    #[serde(deserialize_with = "nullable")]
    pub attributes: Vec<KeyValue>,
    #[prost(uint32, tag = "4")]
    #[serde(deserialize_with = "number")]
    pub dropped_attributes_count: u32,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Link {
    #[prost(bytes = "vec", tag = "1")]
    #[serde(deserialize_with = "hex")]
    pub trace_id: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    #[serde(deserialize_with = "hex")]
    pub span_id: Vec<u8>,
    #[prost(message, repeated, tag = "4")]
    #[serde(deserialize_with = "nullable")]
    pub attributes: Vec<KeyValue>,
    #[prost(string, tag = "3")]
    #[serde(deserialize_with = "nullable")]
    pub trace_state: String,
    #[prost(uint32, tag = "5")]
    #[serde(deserialize_with = "number")]
    pub dropped_attributes_count: u32,
    #[prost(fixed32, tag = "6")]
    #[serde(deserialize_with = "number")]
    pub flags: u32,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Status {
    #[prost(string, tag = "2")]
    #[serde(deserialize_with = "nullable")]
    pub message: String,
    #[prost(int32, tag = "3")]
    #[serde(deserialize_with = "status")]
    pub code: i32,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Resource {
    #[prost(message, repeated, tag = "1")]
    #[serde(deserialize_with = "nullable")]
    pub attributes: Vec<KeyValue>,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Scope {
    #[prost(string, tag = "1")]
    #[serde(deserialize_with = "nullable")]
    pub name: String,
    #[prost(string, tag = "2")]
    #[serde(deserialize_with = "nullable")]
    pub version: String,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KeyValue {
    #[prost(string, tag = "1")]
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[prost(message, optional, tag = "2")]
    pub value: Option<AnyValue>,
}

#[derive(Clone, PartialEq, Message)]
pub struct AnyValue {
    #[prost(oneof = "Any", tags = "1, 2, 3, 4, 5, 6, 7")]
    pub value: Option<Any>,
}

#[derive(Clone, PartialEq, prost::Oneof)]
pub enum Any {
    #[prost(string, tag = "1")]
    Text(String),
    #[prost(bool, tag = "2")]
    Bool(bool),
    #[prost(int64, tag = "3")]
    Int(i64),
    #[prost(double, tag = "4")]
    Double(f64),
    #[prost(message, tag = "5")]
    Array(ArrayValue),
    #[prost(message, tag = "6")]
    Map(KeyValueList),
    #[prost(bytes = "vec", tag = "7")]
    Bytes(Vec<u8>),
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default)]
pub struct ArrayValue {
    #[prost(message, repeated, tag = "1")]
    #[serde(deserialize_with = "nullable")]
    pub values: Vec<AnyValue>,
}

#[derive(Clone, PartialEq, Message, Deserialize)]
#[serde(default)]
pub struct KeyValueList {
    #[prost(message, repeated, tag = "1")]
    #[serde(deserialize_with = "nullable")]
    pub values: Vec<KeyValue>,
}

impl<'de> Deserialize<'de> for AnyValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Default, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        struct Fields {
            string_value: Option<String>,
            bool_value: Option<bool>,
            int_value: Option<Value>,
            double_value: Option<Value>,
            array_value: Option<ArrayValue>,
            kvlist_value: Option<KeyValueList>,
            bytes_value: Option<String>,
        }
        let fields = Fields::deserialize(deserializer)?;
        let value = if let Some(text) = fields.string_value {
            Some(Any::Text(text))
        } else if let Some(value) = fields.bool_value {
            Some(Any::Bool(value))
        } else if let Some(value) = fields.int_value {
            Some(Any::Int(integer(&value).ok_or_else(|| {
                D::Error::custom("intValue is not an integer")
            })?))
        } else if let Some(value) = fields.double_value {
            let number = value.as_f64().or_else(|| value.as_str()?.parse().ok());
            let number = number.ok_or_else(|| D::Error::custom("doubleValue is not a number"))?;
            Some(Any::Double(number))
        } else if let Some(array) = fields.array_value {
            Some(Any::Array(array))
        } else if let Some(list) = fields.kvlist_value {
            Some(Any::Map(list))
        } else if let Some(text) = fields.bytes_value {
            let bytes = BASE64_STANDARD.decode(text).map_err(D::Error::custom)?;
            Some(Any::Bytes(bytes))
        } else {
            None
        };
        Ok(Self { value })
    }
}

/// The value of an attribute as PostHog keeps it, so that a filter finds new ones and those
/// that were copied from there: 440.0 is `440`, and bytes are base64 without quotes.
pub fn attribute_text(value: Value) -> String {
    let whole = value.as_f64().filter(|_| value.is_f64());
    let whole = whole.filter(|number| number.fract() == 0.0 && number.abs() < 1e15);
    match (whole, value) {
        (Some(number), _) => format!("{number:.0}"),
        (_, Value::Null) => String::new(),
        (_, Value::String(text)) => text,
        (_, value) => value.to_string(),
    }
}

impl AnyValue {
    pub fn into_json(self) -> Value {
        match self.value {
            None => Value::Null,
            Some(Any::Text(text)) => text.into(),
            Some(Any::Bool(value)) => value.into(),
            Some(Any::Int(value)) => value.into(),
            Some(Any::Double(value)) => value.into(),
            Some(Any::Array(array)) => array.values.into_iter().map(Self::into_json).collect(),
            Some(Any::Map(list)) => {
                let fields = list.values.into_iter().map(|field| {
                    let value = field.value.map_or(Value::Null, Self::into_json);
                    (field.key, value)
                });
                Value::Object(fields.collect())
            }
            Some(Any::Bytes(bytes)) => BASE64_STANDARD.encode(bytes).into(),
        }
    }

    pub fn into_attribute(self) -> String {
        attribute_text(self.into_json())
    }

    /// Text as it is, everything else as JSON.
    pub fn into_text(self) -> String {
        match self.value {
            None => String::new(),
            Some(Any::Text(text)) => text,
            value => Self { value }.into_json().to_string(),
        }
    }
}

/// null is the same as nothing.
fn nullable<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

fn integer(value: &Value) -> Option<i64> {
    let from_float = |number: f64| {
        // Some SDKs in JavaScript write 1.0 or 1e3.
        (number.fract() == 0.0 && number.abs() < 9.0e18).then_some(number as i64)
    };
    match value {
        Value::Number(number) => number.as_i64().or_else(|| from_float(number.as_f64()?)),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn nanos<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    let value = Value::deserialize(deserializer)?;
    let number = match &value {
        Value::Null => Some(0),
        Value::Number(number) => number.as_u64().or_else(|| {
            let number = number.as_f64()?;
            (number >= 0.0).then_some(number as u64)
        }),
        Value::String(text) if text.is_empty() => Some(0),
        Value::String(text) => text.parse().ok(),
        _ => None,
    };
    number.ok_or_else(|| D::Error::custom("a time is not a number of nanoseconds"))
}

fn number<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(0);
    }
    let number = integer(&value).and_then(|number| u32::try_from(number).ok());
    number.ok_or_else(|| D::Error::custom("not a number"))
}

fn hex<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    let text: String = nullable(deserializer)?;
    let digits = text.as_bytes();
    let digit = |byte: u8| char::from(byte).to_digit(16);
    let bytes: Option<Vec<u8>> = digits
        .chunks(2)
        .map(|pair| match pair {
            &[high, low] => u8::try_from(digit(high)? * 16 + digit(low)?).ok(),
            _ => None,
        })
        .collect();
    bytes.ok_or_else(|| D::Error::custom("an id is not hex"))
}

/// Enums are numbers, but their names are allowed too.
fn choice<'de, D: Deserializer<'de>>(
    deserializer: D,
    names: &[&str],
    prefix: &str,
) -> Result<i32, D::Error> {
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(0);
    }
    if let Some(number) = integer(&value).and_then(|number| i32::try_from(number).ok()) {
        return Ok(number);
    }
    let name = value.as_str().and_then(|name| name.strip_prefix(prefix));
    let index = name.and_then(|name| names.iter().position(|known| *known == name));
    let index = index.and_then(|index| i32::try_from(index).ok());
    index.ok_or_else(|| D::Error::custom("unknown value"))
}

fn severity<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i32, D::Error> {
    const NAMES: [&str; 25] = [
        "UNSPECIFIED",
        "TRACE",
        "TRACE2",
        "TRACE3",
        "TRACE4",
        "DEBUG",
        "DEBUG2",
        "DEBUG3",
        "DEBUG4",
        "INFO",
        "INFO2",
        "INFO3",
        "INFO4",
        "WARN",
        "WARN2",
        "WARN3",
        "WARN4",
        "ERROR",
        "ERROR2",
        "ERROR3",
        "ERROR4",
        "FATAL",
        "FATAL2",
        "FATAL3",
        "FATAL4",
    ];
    choice(deserializer, &NAMES, "SEVERITY_NUMBER_")
}

fn kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i32, D::Error> {
    const NAMES: [&str; 6] = [
        "UNSPECIFIED",
        "INTERNAL",
        "SERVER",
        "CLIENT",
        "PRODUCER",
        "CONSUMER",
    ];
    choice(deserializer, &NAMES, "SPAN_KIND_")
}

fn status<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i32, D::Error> {
    choice(deserializer, &["UNSET", "OK", "ERROR"], "STATUS_CODE_")
}

pub trait Request: Message + Default + DeserializeOwned {
    fn append(&mut self, other: Self);
}

impl Request for LogsRequest {
    fn append(&mut self, other: Self) {
        self.resource_logs.extend(other.resource_logs);
    }
}

impl Request for TracesRequest {
    fn append(&mut self, other: Self) {
        self.resource_spans.extend(other.resource_spans);
    }
}

/// The content type is often wrong, so the body decides: protobuf starts with the tag of
/// the first field, or is empty. JSON may also be several objects, one per line.
pub fn parse<R: Request>(body: &[u8]) -> Result<R, String> {
    let is_text = body.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'{');
    let proto = |body| R::decode(body).map_err(|error| error.to_string());
    if !is_text {
        return proto(body);
    }
    // A line break is also the tag of the first field.
    if body[0] == b'\n'
        && let Ok(request) = proto(body)
    {
        return Ok(request);
    }
    let mut all = R::default();
    for part in serde_json::Deserializer::from_slice(body).into_iter::<R>() {
        all.append(part.map_err(|error| error.to_string())?);
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_are_as_in_posthog() {
        let text = |value: Any| AnyValue { value: Some(value) }.into_attribute();
        assert_eq!(text(Any::Double(440.0)), "440");
        assert_eq!(text(Any::Double(-3.0)), "-3");
        assert_eq!(text(Any::Double(440.125)), "440.125");
        assert_eq!(text(Any::Int(440)), "440");
        assert_eq!(text(Any::Bool(true)), "true");
        assert_eq!(text(Any::Text("440.0".into())), "440.0");
        assert_eq!(text(Any::Bytes(b"\x00\x01binary".to_vec())), "AAFiaW5hcnk=");
        assert_eq!(AnyValue { value: None }.into_attribute(), "");
    }
}
