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
            #[serde(deserialize_with = "optional")]
            int_value: Option<Value>,
            #[serde(deserialize_with = "optional")]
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

/// A number, a text or null. Lists and objects take many times their text, and are wrong here.
fn scalar<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Value, D::Error> {
    struct Scalar;
    impl serde::de::Visitor<'_> for Scalar {
        type Value = Value;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a number or a text")
        }
        fn visit_unit<E>(self) -> Result<Value, E> {
            Ok(Value::Null)
        }
        fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
            Ok(value.into())
        }
        fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
            Ok(value.into())
        }
        fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
            Ok(value.into())
        }
        fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
            Ok(value.into())
        }
        fn visit_str<E>(self, value: &str) -> Result<Value, E> {
            Ok(value.into())
        }
    }
    deserializer.deserialize_any(Scalar)
}

fn optional<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Ok(Some(scalar(deserializer)?).filter(|value| !value.is_null()))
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
    let value = scalar(deserializer)?;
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
    let value = scalar(deserializer)?;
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
    let value = scalar(deserializer)?;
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

/// Lists grow by doubling, so up to half of their memory is empty.
const fn in_list<T>() -> usize {
    2 * size_of::<T>()
}
const ROW: usize = if in_list::<Span>() > in_list::<LogRecord>() {
    in_list::<Span>()
} else {
    in_list::<LogRecord>()
};
/// Room for the first items of a list.
const LIST: usize = 128;

/// Memory for the messages of a body, besides its texts, without making them: an empty row
/// has two bytes in protobuf and takes hundreds. Less what twice the body has room for, as
/// each upload counts that already.
pub fn parsed_bytes(body: &[u8]) -> usize {
    let bytes = match is_text(body) {
        true => json_bytes(body).max(match body[0] {
            b'\n' => proto_bytes(body),
            _ => 0,
        }),
        false => proto_bytes(body),
    };
    bytes.saturating_sub(2 * body.len())
}

fn is_text(body: &[u8]) -> bool {
    body.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'{')
}

fn json_bytes(body: &[u8]) -> usize {
    let (mut sum, mut depth, mut last) = (0, 0_usize, b' ');
    let mut bytes = body.iter();
    while let Some(byte) = bytes.next() {
        match byte {
            b'{' => {
                depth += 1;
                sum += match (depth, last) {
                    // Request, resource, scope, and then a log or span.
                    (4, _) => ROW,
                    // The value of a field is inside of what has the field.
                    (_, b':') => 0,
                    _ => in_list::<SpanEvent>(),
                };
            }
            b'}' => depth = depth.saturating_sub(1),
            b'[' => sum += LIST,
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
        if !byte.is_ascii_whitespace() {
            last = *byte;
        }
    }
    sum
}

/// The messages that can be there many times, or have such.
#[derive(Clone, Copy)]
enum Part {
    Request,
    Source,
    Resource,
    Group,
    Row,
    Event,
    Link,
    Field,
    Value,
    List,
    Fields,
}

fn proto_bytes(mut body: &[u8]) -> usize {
    /// `None` if it is not valid. `decode` explains that, but has made all before it.
    fn walk(body: &mut &[u8], part: Part, depth: usize, sum: &mut usize) -> Option<()> {
        use prost::encoding::{DecodeContext, WireType, decode_key, decode_varint, skip_field};

        while !body.is_empty() {
            let (tag, kind) = decode_key(body).ok()?;
            let (inner, bytes) = match (part, tag) {
                (Part::Request, 1) => (Part::Source, in_list::<ResourceSpans>()),
                (Part::Source, 1) => (Part::Resource, LIST),
                (Part::Source, 2) => (Part::Group, in_list::<ScopeSpans>()),
                (Part::Group, 2) => (Part::Row, ROW),
                // Attributes of logs and spans have different numbers.
                (Part::Row, 6 | 9) | (Part::Event, 3) | (Part::Link, 4) => {
                    (Part::Field, in_list::<KeyValue>())
                }
                (Part::Resource | Part::Fields, 1) => (Part::Field, in_list::<KeyValue>()),
                (Part::Row, 11) => (Part::Event, in_list::<SpanEvent>()),
                (Part::Row, 13) => (Part::Link, in_list::<Link>()),
                (Part::Row, 5) | (Part::Field, 2) => (Part::Value, 0),
                (Part::List, 1) => (Part::Value, in_list::<AnyValue>()),
                (Part::Value, 5) => (Part::List, LIST),
                (Part::Value, 6) => (Part::Fields, 2 * LIST),
                _ => {
                    skip_field(kind, tag, body, DecodeContext::default()).ok()?;
                    continue;
                }
            };
            // Such as the kind of a span, which has the number of the attributes of a log.
            if kind != WireType::LengthDelimited {
                skip_field(kind, tag, body, DecodeContext::default()).ok()?;
                continue;
            }
            let size = usize::try_from(decode_varint(body).ok()?).ok()?;
            let (mut own, rest) = body.split_at_checked(size)?;
            *sum = sum.saturating_add(bytes);
            // Prost takes 100 levels, and each level of a value has three.
            if depth < 320 {
                // A trace id of a log has the number of the attributes of a span, and need
                // not be valid as such.
                let _ = walk(&mut own, inner, depth + 1, sum);
            }
            *body = rest;
        }
        Some(())
    }
    let mut sum = 0;
    let _ = walk(&mut body, Part::Request, 0, &mut sum);
    sum
}

/// The content type is often wrong, so the body decides: protobuf starts with the tag of
/// the first field, or is empty. JSON may also be several objects, one per line.
pub fn parse<R: Request>(body: &[u8]) -> Result<R, String> {
    let proto = |body| R::decode(body).map_err(|error| error.to_string());
    if !is_text(body) {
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

    fn field(tag: u8, inner: &[u8]) -> Vec<u8> {
        let mut out = vec![tag << 3 | 2];
        prost::encoding::encode_varint(inner.len() as u64, &mut out);
        out.extend(inner);
        out
    }

    #[test]
    fn small_messages_count_with_what_they_take() {
        const MB: usize = 1_000_000;
        let spans = |rows: &[u8]| field(1, &field(2, rows));
        let empty = [0x12, 0].repeat(MB);
        let attributes = field(2, &[0x4a, 0].repeat(MB));
        let json = |row: &str| {
            let rows = vec![row; MB / 2].join(",");
            let body = format!(r#"{{"resourceSpans":[{{"scopeSpans":[{{"spans":[{rows}]}}]}}]}}"#);
            body.into_bytes()
        };
        let one = format!(r#"{{"attributes":[{}]}}"#, vec!["{}"; MB / 2].join(","));
        let one = format!(r#"{{"resourceSpans":[{{"scopeSpans":[{{"spans":[{one}]}}]}}]}}"#);
        for (body, least) in [
            (spans(&empty), MB * size_of::<Span>()),
            (spans(&attributes), MB * size_of::<KeyValue>()),
            (json("{}"), MB / 2 * size_of::<Span>()),
            (one.into_bytes(), MB / 2 * size_of::<KeyValue>()),
        ] {
            assert!(parsed_bytes(&body) >= least, "{}", parsed_bytes(&body));
            // What comes before a mistake is made too.
            let mut broken = body.clone();
            broken.extend([0x0a, 200]);
            assert!(parsed_bytes(&broken) >= least);
        }
        // Ordinary ones need nothing besides.
        let log = r#"{"timeUnixNano":"1700000000000000000","severityText":"INFO","body":{"stringValue":"GET /a took 12 ms"},"attributes":[{"key":"http.method","value":{"stringValue":"GET"}},{"key":"http.status","value":{"intValue":"200"}}]}"#;
        let logs = vec![log; 1000].join(",");
        let body = format!(r#"{{"resourceLogs":[{{"scopeLogs":[{{"logRecords":[{logs}]}}]}}]}}"#);
        assert!(
            parsed_bytes(body.as_bytes()) < 2 * body.len(),
            "{}",
            parsed_bytes(body.as_bytes())
        );
        let request: LogsRequest = parse(body.as_bytes()).unwrap();
        assert!(parsed_bytes(&request.encode_to_vec()) < 8 * body.len());
    }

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
