//! `/i/v1/analytics/events`: every event gets its own answer. See
//! `docs/compat/sdk/capture-v1.md`.
//!
//! SDKs take an event that the answer does not mention as delivered, so an answer
//! with status 200 mentions all of them, and says `ok` only for what is stored.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;

use app_core::context::Context;
use app_core::event::{CapturedEvent, LogRecord as _};
use app_core::log::{LogError, Stream};
use axum::Json;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::de::{
    DeserializeSeed, Deserializer, Error as _, IgnoredAny, MapAccess, SeqAccess, Visitor,
};
use serde::ser::{SerializeMap as _, Serializer};
use serde::{Deserialize, Serialize};
use serde_json::error::Category;
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::body::{self, BodyError, Buffer, Encoding, Unpacked, receive};
use crate::http::{self, OVERLOADED};
use crate::intake::{Hold, Intake, MAX_EVENTS, Refused};
use crate::json::{self, Object};
use crate::properties::{Properties, clean_id, is_too_big};
use crate::{store, timestamp};

const SENT_BYTES: usize = 10 * 1024 * 1024;
const DECODED_BYTES: usize = 50 * 1024 * 1024;
/// Of names and distinct ids.
const MAX_NAME_BYTES: usize = 200;
/// Memory for one event besides its text and its record: while it is read, and for its
/// answer.
const EVENT_BYTES: usize = 1024;

const REQUEST_ID: HeaderName = HeaderName::from_static("posthog-request-id");

/// Ids that a broken integration sends for everybody. Persons are not touched then.
const PLACEHOLDER_IDS: [&str; 20] = [
    "0",
    "00000000-0000-0000-0000-000000000000",
    "[object object]",
    "anonymous",
    "anonymous-user",
    "backend",
    "distinct_id",
    "distinctid",
    "email",
    "false",
    "guest",
    "id",
    "nan",
    "none",
    "not_authenticated",
    "null",
    "system",
    "true",
    "undefined",
    "user",
];

#[derive(Debug)]
struct Error {
    status: StatusCode,
    code: &'static str,
    text: String,
    retry_after: Option<HeaderValue>,
}

impl Error {
    fn new(status: StatusCode, code: &'static str, text: impl Into<String>) -> Self {
        Self {
            status,
            code,
            text: text.into(),
            retry_after: None,
        }
    }

    fn bad(code: &'static str, text: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code, text)
    }

    fn header(text: impl fmt::Display) -> Self {
        Self::bad(
            "invalid_header_value",
            format!("invalid header value: {text}"),
        )
    }

    fn unavailable() -> Self {
        let status = StatusCode::SERVICE_UNAVAILABLE;
        Self {
            retry_after: Some(OVERLOADED),
            ..Self::new(status, "service_unavailable", "Service Unavailable")
        }
    }

    fn parsing(text: impl fmt::Display) -> Self {
        let text = format!("Failed to parse request body: {text}.");
        Self::bad("request_parsing_error", text)
    }

    fn too_large(text: impl fmt::Display) -> Self {
        let status = StatusCode::PAYLOAD_TOO_LARGE;
        Self::new(
            status,
            "payload_too_large",
            format!("payload too large: {text}"),
        )
    }
}

impl From<BodyError> for Error {
    fn from(error: BodyError) -> Self {
        match error {
            BodyError::TooLarge(limit) => Self::too_large(format_args!("over {limit} bytes")),
            BodyError::Busy => Self::unavailable(),
            BodyError::Stalled(bytes) => Self {
                retry_after: Some(HeaderValue::from_static("1")),
                ..Self::new(
                    StatusCode::REQUEST_TIMEOUT,
                    "body_read_timeout",
                    format!("body read stalled after receiving {bytes} bytes"),
                )
            },
            BodyError::Closed | BodyError::Corrupt => {
                Self::bad("request_decoding_error", "Failed to decode request body.")
            }
        }
    }
}

impl From<Refused> for Error {
    fn from(refused: Refused) -> Self {
        BodyError::from(refused).into()
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        let what = match error.classify() {
            Category::Syntax => "invalid JSON",
            Category::Data => "wrong JSON type or value",
            Category::Eof => "unexpected end of JSON",
            Category::Io => "unreadable body",
        };
        let (line, column) = (error.line(), error.column());
        Self::parsing(format_args!("{what} at line {line}, column {column}"))
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        #[derive(Serialize)]
        struct Body {
            error: &'static str,
            error_description: String,
            error_uri: &'static str,
        }
        let body = Body {
            error: self.code,
            error_description: self.text,
            error_uri: "https://posthog.com/docs/api",
        };
        let mut response = (self.status, Json(body)).into_response();
        if let Some(seconds) = self.retry_after {
            response.headers_mut().insert(header::RETRY_AFTER, seconds);
        }
        response
    }
}

/// Sends the id of the request back, also with errors.
pub async fn echo_request_id(request: Request, next: Next) -> Response {
    let id = request.headers().get(REQUEST_ID).cloned();
    let mut response = next.run(request).await;
    if let Some(id) = id {
        response.headers_mut().insert(REQUEST_ID, id);
    }
    response
}

struct Head {
    token: String,
    /// Clock of the client.
    sent_at: DateTime<Utc>,
    now: DateTime<Utc>,
    encoding: Encoding,
    /// Name and version of the SDK.
    library: Option<(String, String)>,
    ip: Option<IpAddr>,
}

impl Head {
    fn read(headers: &HeaderMap, now: DateTime<Utc>, ip: Option<IpAddr>) -> Result<Self, Error> {
        const REQUIRED: [&str; 6] = [
            "PostHog-Sdk-Info",
            "PostHog-Attempt",
            "PostHog-Request-Id",
            "PostHog-Request-Timestamp",
            "content-type",
            "user-agent",
        ];
        if !headers.contains_key(header::AUTHORIZATION) {
            let status = StatusCode::UNAUTHORIZED;
            let text = "missing Authorization header";
            return Err(Error::new(status, "missing_authorization", text));
        }
        let missing = REQUIRED.iter().filter(|name| !headers.contains_key(**name));
        let missing: Vec<&&str> = missing.collect();
        if !missing.is_empty() {
            let text = format!("request is missing required headers: {missing:?}");
            return Err(Error::bad("missing_required_headers", text));
        }
        let text = |name: &str| {
            let value = headers.get(name).and_then(|value| value.to_str().ok());
            let wrong =
                || Error::header(format_args!("{name} contains non-visible ASCII characters"));
            value.ok_or_else(wrong)
        };

        let token = match text("authorization")?.split_at_checked(7) {
            Some((scheme, token)) if scheme.eq_ignore_ascii_case("Bearer ") => token.trim(),
            _ => return Err(Error::header("Authorization must use Bearer scheme")),
        };
        if http::token_problem(token).is_some() {
            let status = StatusCode::UNAUTHORIZED;
            let text = "The provided API token is not valid.";
            return Err(Error::new(status, "invalid_api_token", text));
        }
        let content_type = text("content-type")?;
        let mime = content_type.split(';').next().unwrap_or_default().trim();
        if !mime.eq_ignore_ascii_case("application/json") {
            let status = StatusCode::UNSUPPORTED_MEDIA_TYPE;
            let text = format!("unsupported content type: {content_type}");
            return Err(Error::new(status, "unsupported_content_type", text));
        }
        let encoding = if headers.contains_key(header::CONTENT_ENCODING) {
            let name = text("content-encoding")?;
            match &*name.to_ascii_lowercase() {
                "gzip" => Encoding::Gzip,
                "deflate" => Encoding::Deflate,
                "br" => Encoding::Brotli,
                "zstd" => Encoding::Zstd,
                _ => {
                    let status = StatusCode::UNSUPPORTED_MEDIA_TYPE;
                    let text = format!("unsupported content encoding: {name}");
                    return Err(Error::new(status, "unsupported_encoding", text));
                }
            }
        } else {
            Encoding::Identity
        };
        let id = text("PostHog-Request-Id")?;
        if Uuid::parse_str(id).is_err() {
            let text = format_args!("PostHog-Request-Id is not a valid UUID: {id}");
            return Err(Error::header(text));
        }
        let attempt = text("PostHog-Attempt")?;
        if !attempt.parse::<u32>().is_ok_and(|number| number > 0) {
            let text = format_args!("PostHog-Attempt must be a positive integer: {attempt}");
            return Err(Error::header(text));
        }
        let sent = text("PostHog-Request-Timestamp")?;
        let sent_at = DateTime::parse_from_rfc3339(sent).map_err(|_| {
            let text = format_args!("PostHog-Request-Timestamp is not valid RFC 3339: {sent}");
            Error::header(text)
        })?;
        text("user-agent")?;
        let info = text("PostHog-Sdk-Info")?;
        let library = info.rsplit_once('/').filter(|_| info.len() <= 200);
        let library = library.map(|(name, version)| (name.trim(), version.trim()));
        let library = library.filter(|(name, version)| !name.is_empty() && !version.is_empty());
        Ok(Self {
            token: token.to_owned(),
            sent_at: sent_at.to_utc(),
            now,
            encoding,
            library: library.map(|(name, version)| (name.to_owned(), version.to_owned())),
            ip,
        })
    }
}

/// A field that must be a string. Other values are kept as their kind, for the error.
#[derive(Default)]
enum Text<'a> {
    #[default]
    Missing,
    Is(Cow<'a, str>),
    /// `null`, `number` and so on.
    Wrong(&'static str),
}

impl<'de: 'a, 'a> Deserialize<'de> for Text<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Any;
        impl<'de> Visitor<'de> for Any {
            type Value = Text<'de>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any JSON value")
            }

            fn visit_borrowed_str<E>(self, text: &'de str) -> Result<Text<'de>, E> {
                Ok(Text::Is(Cow::Borrowed(text)))
            }

            fn visit_str<E>(self, text: &str) -> Result<Text<'de>, E> {
                Ok(Text::Is(Cow::Owned(text.to_owned())))
            }

            fn visit_unit<E>(self) -> Result<Text<'de>, E> {
                Ok(Text::Wrong("null"))
            }

            fn visit_bool<E>(self, _: bool) -> Result<Text<'de>, E> {
                Ok(Text::Wrong("boolean"))
            }

            fn visit_i64<E>(self, _: i64) -> Result<Text<'de>, E> {
                Ok(Text::Wrong("number"))
            }

            fn visit_u64<E>(self, _: u64) -> Result<Text<'de>, E> {
                Ok(Text::Wrong("number"))
            }

            fn visit_f64<E>(self, _: f64) -> Result<Text<'de>, E> {
                Ok(Text::Wrong("number"))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Text<'de>, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Text::Wrong("array"))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Text<'de>, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Text::Wrong("object"))
            }
        }
        deserializer.deserialize_any(Any)
    }
}

impl Text<'_> {
    fn required(&self, name: impl fmt::Display) -> Result<&str, Error> {
        match self {
            Self::Is(text) => Ok(text),
            Self::Missing => Err(Error::parsing(format_args!("{name} is missing"))),
            Self::Wrong(kind) => {
                let text = format_args!("{name} must be a string, got {kind}");
                Err(Error::parsing(text))
            }
        }
    }

    fn optional(&self, name: impl fmt::Display) -> Result<Option<&str>, Error> {
        match self {
            Self::Missing | Self::Wrong("null") => Ok(None),
            _ => self.required(name).map(Some),
        }
    }
}

#[derive(Deserialize)]
struct Event<'a> {
    #[serde(borrow, default)]
    event: Text<'a>,
    #[serde(borrow, default)]
    uuid: Text<'a>,
    #[serde(borrow, default)]
    distinct_id: Text<'a>,
    #[serde(borrow, default)]
    timestamp: Text<'a>,
    #[serde(borrow, default)]
    session_id: Text<'a>,
    #[serde(borrow, default)]
    window_id: Text<'a>,
    #[serde(borrow, default)]
    options: Option<&'a RawValue>,
    /// `null` is not the same as nothing, so this is no `Option`.
    #[serde(borrow, default = "no_properties")]
    properties: &'a RawValue,
}

fn no_properties<'a>() -> &'a RawValue {
    static EMPTY: std::sync::LazyLock<Box<RawValue>> =
        std::sync::LazyLock::new(|| Object::with_capacity(0).finish().unwrap_or_default());
    &EMPTY
}

#[derive(Default)]
struct Batch<'a> {
    created_at: Option<Text<'a>>,
    historical_migration: Option<&'a RawValue>,
    capture_internal: Option<&'a RawValue>,
    batch: Option<Vec<Event<'a>>>,
}

/// Reads a batch, and pays for its events before they are in memory.
struct BatchReader<'c> {
    hold: &'c mut Hold,
    refused: &'c mut Option<Error>,
}

impl<'de> Visitor<'de> for BatchReader<'_> {
    type Value = Batch<'de>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a batch")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> Result<Batch<'de>, A::Error> {
        let mut batch = Batch::default();
        while let Some(key) = map.next_key::<&RawValue>()? {
            let repeated = match json::string(key).as_deref() {
                Some("created_at") => batch.created_at.replace(map.next_value()?).is_some(),
                Some("historical_migration") => {
                    let value = map.next_value()?;
                    batch.historical_migration.replace(value).is_some()
                }
                Some("capture_internal") => {
                    batch.capture_internal.replace(map.next_value()?).is_some()
                }
                Some("batch") => {
                    let events = EventsReader(&mut self);
                    batch.batch.replace(map.next_value_seed(events)?).is_some()
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                    false
                }
            };
            if repeated {
                return Err(A::Error::custom("duplicate field"));
            }
        }
        if batch.batch.is_none() {
            return Err(A::Error::missing_field("batch"));
        }
        Ok(batch)
    }
}

struct EventsReader<'r, 'c>(&'r mut BatchReader<'c>);

impl<'de> DeserializeSeed<'de> for EventsReader<'_, '_> {
    type Value = Vec<Event<'de>>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for EventsReader<'_, '_> {
    type Value = Vec<Event<'de>>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a sequence")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut events = Vec::new();
        while let Some(event) = seq.next_element()? {
            let refused = if events.len() == MAX_EVENTS {
                Some(Error::too_large(format_args!("over {MAX_EVENTS} events")))
            } else {
                self.0.hold.grow(EVENT_BYTES).err().map(Error::from)
            };
            if let Some(refused) = refused {
                *self.0.refused = Some(refused);
                return Err(A::Error::custom("refused"));
            }
            events.push(event);
        }
        Ok(events)
    }
}

fn read_batch<'a>(text: &'a [u8], hold: &mut Hold) -> Result<Batch<'a>, Error> {
    let mut refused = None;
    let reader = BatchReader {
        hold,
        refused: &mut refused,
    };
    let mut deserializer = serde_json::Deserializer::from_slice(text);
    let batch = deserializer
        .deserialize_map(reader)
        .and_then(|batch| deserializer.end().map(|()| batch));
    batch.map_err(|error| refused.unwrap_or_else(|| error.into()))
}

/// SDKs in loosely typed languages send booleans as text or numbers.
fn boolean(raw: Option<&RawValue>) -> Result<Option<bool>, ()> {
    let Some(raw) = raw.filter(|raw| !json::is_null(raw)) else {
        return Ok(None);
    };
    let text = json::string(raw);
    let text = text.as_deref().unwrap_or(raw.get()).trim();
    match &*text.to_ascii_lowercase() {
        "" => Ok(None),
        "true" | "t" | "yes" | "y" | "on" => Ok(Some(true)),
        "false" | "f" | "no" | "n" | "off" => Ok(Some(false)),
        number => match number.parse::<f64>() {
            Ok(number) if number.is_finite() => Ok(Some(number != 0.0)),
            _ => Err(()),
        },
    }
}

#[derive(Default)]
struct Options {
    cookieless_mode: Option<bool>,
    disable_skew_correction: Option<bool>,
    process_person_profile: Option<bool>,
    product_tour_id: Option<String>,
}

impl Options {
    fn read(raw: Option<&RawValue>) -> Result<Self, ()> {
        let Some(object) = raw.filter(|raw| !json::is_null(raw)) else {
            return Ok(Self::default());
        };
        if !json::is_object(object) {
            return Err(());
        }
        let (mut cookieless, mut skew, mut person, mut tour) = (None, None, None, None);
        json::each(object, |key, value| match json::string(key).as_deref() {
            Some("cookieless_mode") => cookieless = Some(value),
            Some("disable_skew_correction") => skew = Some(value),
            Some("process_person_profile") => person = Some(value),
            Some("product_tour_id") => tour = Some(value),
            _ => {}
        });
        Ok(Self {
            cookieless_mode: boolean(cookieless)?,
            disable_skew_correction: boolean(skew)?,
            process_person_profile: boolean(person)?,
            product_tour_id: match tour.filter(|raw| !json::is_null(raw)) {
                None => None,
                Some(raw) => match json::string(raw) {
                    Some(text) if text.trim().is_empty() => None,
                    Some(text) => Some(text.into_owned()),
                    None => {
                        let number: serde_json::Number =
                            serde_json::from_str(raw.get()).map_err(|_| ())?;
                        if number.is_f64() {
                            return Err(());
                        }
                        Some(number.to_string())
                    }
                },
            },
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Ok,
    Drop,
    Retry,
}

#[derive(Serialize)]
struct Answer {
    result: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<&'static str>,
    /// Later events with the same uuid, which are not stored.
    #[serde(skip_serializing_if = "is_zero")]
    duplicates_dropped: u32,
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde wants a reference")]
fn is_zero(number: &u32) -> bool {
    *number == 0
}

/// Answers in the order of the events.
struct Answers(Vec<(Uuid, Answer)>);

impl Serialize for Answers {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Results<'a>(&'a Answers);
        impl Serialize for Results<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_map(self.0.0.iter().map(|(uuid, answer)| (uuid, answer)))
            }
        }
        let mut body = serializer.serialize_map(Some(1))?;
        body.serialize_entry("results", &Results(self))?;
        body.end()
    }
}

struct Prepared {
    answers: Answers,
    /// With the index of the answer.
    records: Vec<(usize, Bytes)>,
    /// About events that were dropped.
    notices: Vec<Bytes>,
    _hold: Hold,
}

pub async fn handle(context: Context, intake: Arc<Intake>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let ip = http::client_ip(&context.config, &parts);
    let head = if http::is_mirrored(&parts.headers) {
        Err(Error::bad("mirrored", http::MIRRORED))
    } else {
        Head::read(&parts.headers, intake.now(), ip)
    };
    let head = match head {
        Ok(head) => head,
        Err(error) => {
            body::discard(body, SENT_BYTES).await;
            return error.into_response();
        }
    };
    let is_ai = parts.uri.path().contains("/ai/");
    let (log, token, now) = (context.clone(), head.token.clone(), head.now);
    let result = async {
        let received = receive(&intake, body, SENT_BYTES).await?;
        let encoding = head.encoding;
        if received.buffer.as_slice().is_empty() && encoding == Encoding::Identity {
            return Err(Error::bad("empty_body", "request body is empty"));
        }
        let stored = store::finish(async move {
            let _place = received.place;
            let unpacked = body::unpack(encoding, received.buffer)?;
            let need = match &unpacked {
                Unpacked::Now(_) => None,
                Unpacked::Later { size, .. } => Some(store::events_need(*size)),
            };
            let work = move || {
                let text = match unpacked {
                    Unpacked::Now(text) => text,
                    Unpacked::Later { body, .. } if encoding == Encoding::Identity => body,
                    Unpacked::Later { body, .. } => {
                        body::decompress(encoding, &body, DECODED_BYTES)?
                    }
                };
                prepare(text, &head)
            };
            let done = store::compute(&intake, need, work).await;
            let prepared = done.unwrap_or_else(|| Err(Error::unavailable()))?;
            Ok(store_all(&context, prepared).await)
        });
        stored.await.unwrap_or_else(|| Err(Error::unavailable()))
    };
    let result = result.await;
    let refused = |error: &Error| {
        let status = error.status;
        let is_told = matches!(
            status,
            StatusCode::BAD_REQUEST | StatusCode::PAYLOAD_TOO_LARGE
        );
        let notice = || store::notice(&token, now, "ai_request_refused", "", &error.text);
        (is_ai && is_told).then(notice).flatten()
    };
    let notice = result.as_ref().err().and_then(refused);
    store::notify(&log, notice.into_iter().collect()).await;
    result.unwrap_or_else(Error::into_response)
}

/// Appends the records, and answers `retry` for all that are not stored for sure.
async fn store_all(context: &Context, prepared: Prepared) -> Response {
    let Prepared {
        mut answers,
        mut records,
        notices,
        _hold,
    } = prepared;
    store::notify(context, notices).await;
    let mut retry_after = None;
    // A second time only without records that can never be stored.
    for last in [false, true] {
        if records.is_empty() {
            break;
        }
        let payloads = records.iter().map(|(_, record)| record.clone()).collect();
        let result = store::append(context, Stream::Events, payloads).await;
        match result {
            Ok(()) => break,
            Err(LogError::TooLarge { max, .. })
                if !last && records.iter().any(|(_, record)| record.len() > max) =>
            {
                records.retain(|(index, record)| {
                    let fits = record.len() <= max;
                    if !fits {
                        let answer = &mut answers.0[*index].1;
                        answer.result = Outcome::Drop;
                        answer.details = Some("event_too_big");
                    }
                    fits
                });
            }
            Err(error) => {
                for (index, _) in &records {
                    let answer = &mut answers.0[*index].1;
                    answer.result = Outcome::Retry;
                    answer.details = Some("not_persisted");
                }
                // A full or broken log needs time, and SDKs give up after 4 attempts.
                retry_after = Some(match error {
                    LogError::Full | LogError::Unavailable(_) => OVERLOADED,
                    _ => HeaderValue::from_static("1"),
                });
                break;
            }
        }
    }
    let mut response = Json(answers).into_response();
    if let Some(seconds) = retry_after {
        response.headers_mut().insert(header::RETRY_AFTER, seconds);
    }
    response
}

fn prepare(text: Buffer, head: &Head) -> Result<Prepared, Error> {
    let mut hold = text.hold().another();
    let batch = read_batch(text.as_slice(), &mut hold)?;
    let events = batch.batch.as_deref().unwrap_or_default();

    for (index, event) in events.iter().enumerate() {
        let name = |field| format!("batch[{index}].{field}");
        event.event.required(name("event"))?;
        event.uuid.required(name("uuid"))?;
        event.distinct_id.required(name("distinct_id"))?;
        event.timestamp.required(name("timestamp"))?;
        event.session_id.optional(name("session_id"))?;
        event.window_id.optional(name("window_id"))?;
    }
    let created_at = batch.created_at.unwrap_or_default();
    let created_at = created_at.required("created_at")?;
    if events.is_empty() {
        return Err(Error::bad("empty_batch", "request batch is empty"));
    }
    if DateTime::parse_from_rfc3339(created_at).is_err() {
        let text = format!("invalid batch: created_at is not valid RFC 3339: {created_at}");
        return Err(Error::bad("invalid_batch", text));
    }
    let historical = boolean(batch.historical_migration).ok().flatten() == Some(true);
    let internal = boolean(batch.capture_internal).ok().flatten() == Some(true);

    let mut answers: Vec<(Uuid, Answer)> = Vec::with_capacity(events.len());
    let mut records = Vec::with_capacity(events.len());
    let mut seen = HashMap::with_capacity(events.len());
    let mut notices = vec![];
    for event in events {
        let uuid = event.uuid.required("uuid")?.trim();
        if uuid.is_empty() {
            let text = "event submitted without a uuid";
            return Err(Error::bad("missing_event_uuid", text));
        }
        let uuid = Uuid::parse_str(uuid).map_err(|_| {
            let text = format!("event uuid is not valid: {uuid}");
            Error::bad("invalid_event_uuid", text)
        })?;
        if let Some(&index) = seen.get(&uuid) {
            let (_, answer): &mut (Uuid, Answer) = &mut answers[index];
            answer.duplicates_dropped += 1;
            continue;
        }
        seen.insert(uuid, answers.len());
        let captured = captured(event, uuid, head, historical, internal);
        let encoded = captured.and_then(|captured| {
            let details = captured.skip_person_processing;
            let record = captured.encode().map_err(|_| "serialization_failed")?;
            Ok((record, details.then_some("person_processing_disabled")))
        });
        let (result, details) = match encoded {
            Ok((record, details)) => {
                hold.grow(store::memory(&record))?;
                records.push((answers.len(), record));
                (Outcome::Ok, details)
            }
            Err(reason) => {
                let name = event.event.required("event").unwrap_or_default();
                if reason == "event_too_big" || name.starts_with("$ai_") {
                    notices.extend(store::notice(&head.token, head.now, reason, name, reason));
                }
                (Outcome::Drop, Some(reason))
            }
        };
        let answer = Answer {
            result,
            details,
            duplicates_dropped: 0,
        };
        answers.push((uuid, answer));
    }
    Ok(Prepared {
        answers: Answers(answers),
        records,
        notices,
        _hold: hold,
    })
}

/// `Err` is the reason for dropping this event.
fn captured(
    event: &Event<'_>,
    uuid: Uuid,
    head: &Head,
    historical_migration: bool,
    internal: bool,
) -> Result<CapturedEvent, &'static str> {
    // Not reached: `prepare` has checked that all of them are there.
    let missing = |_: Error| "rejected";
    let name = event.event.required("event").map_err(missing)?;
    match name {
        "$performance_event" => return Err("dropped_performance_event"),
        "" => return Err("missing_event_name"),
        name if name.len() > MAX_NAME_BYTES => return Err("event_name_too_long"),
        _ => {}
    }
    let id = event
        .distinct_id
        .required("distinct_id")
        .map_err(missing)?
        .trim();
    if id.is_empty() {
        return Err("missing_distinct_id");
    }
    if id.len() > MAX_NAME_BYTES {
        return Err("distinct_id_too_large");
    }
    let timestamp = event.timestamp.required("timestamp").map_err(missing)?;
    let timestamp =
        DateTime::parse_from_rfc3339(timestamp).map_err(|_| "invalid_event_timestamp")?;
    if !json::is_object(event.properties) {
        return Err("malformed_event_properties");
    }
    let options = Options::read(event.options).map_err(|()| "invalid_options")?;
    // Checked before anything is copied.
    let length = |field: &Text<'_>| match field {
        Text::Is(text) => text.len(),
        _ => 0,
    };
    let tour = options.product_tour_id.as_ref().map_or(0, String::len);
    let size = json::wire_size(event.properties.get(), false)
        + length(&event.session_id)
        + length(&event.window_id)
        + tour;
    // Prompts can be long.
    let is_allowed = name.starts_with("$ai_") && size <= crate::ai::MAX_EVENT;
    if !is_allowed && is_too_big(&head.token, name, id, size) {
        return Err("event_too_big");
    }

    let mut timestamp = timestamp.to_utc();
    if options.disable_skew_correction != Some(true) {
        timestamp -= head.sent_at - head.now;
    }
    let mut placeholders = PLACEHOLDER_IDS.iter();
    let placeholder = placeholders.any(|placeholder| id.eq_ignore_ascii_case(placeholder));
    let local = std::net::Ipv4Addr::LOCALHOST.into();
    Ok(CapturedEvent {
        token: head.token.clone(),
        uuid,
        event: name.to_owned(),
        distinct_id: clean_id(id),
        timestamp: timestamp::clamp(timestamp, head.now),
        received_at: head.now,
        sent_at: Some(head.sent_at),
        ip: if internal { Some(local) } else { head.ip },
        historical_migration,
        skip_person_processing: placeholder,
        properties: restored(event, &options, head).map_err(|_| "serialization_failed")?,
    })
}

/// The properties with what v1 sends outside of them, which counts more. The name and
/// version of the SDK only fill a gap.
fn restored(
    event: &Event<'_>,
    options: &Options,
    head: &Head,
) -> Result<Box<RawValue>, serde_json::Error> {
    let text = |text: &str| serde_json::to_string(text);
    let flag = |flag: Option<bool>| flag.map(|flag| flag.to_string());
    let field = |field: &Text<'_>| match field {
        Text::Is(value) => text(value).map(Some),
        _ => Ok(None),
    };
    let tour = options.product_tour_id.as_deref().map(text).transpose()?;
    let mut added = vec![
        ("$session_id", field(&event.session_id)?),
        ("$window_id", field(&event.window_id)?),
        ("$cookieless_mode", flag(options.cookieless_mode)),
        ("$ignore_sent_at", flag(options.disable_skew_correction)),
        ("$product_tour_id", tour),
        (
            "$process_person_profile",
            flag(options.process_person_profile),
        ),
    ];
    if let Some((name, version)) = &head.library {
        let sent = Properties::read(Some(event.properties));
        let filled = |raw: Option<&RawValue>| {
            let text = raw.and_then(json::string);
            text.filter(|text| !text.is_empty()).map(Cow::into_owned)
        };
        let lib = filled(sent.lib);
        if lib.is_none() {
            added.push(("$lib", Some(text(name)?)));
        }
        let same = lib.is_none_or(|lib| lib == *name && filled(sent.lib_version).is_none());
        if same {
            added.push(("$lib_version", Some(text(version)?)));
        }
    }
    added.retain(|(_, value)| value.is_some());
    if added.is_empty() {
        return Ok(event.properties.to_owned());
    }
    let more = added
        .iter()
        .flat_map(|(key, value)| [Some(key.len() + 4), value.as_ref().map(String::len)]);
    let more = more.flatten().sum();
    let mut object = Object::copy(event.properties, more, |key| {
        added.iter().any(|(name, _)| *name == key)
    });
    for (key, value) in &added {
        if let Some(value) = value {
            object.entry(&text(key)?, value);
        }
    }
    object.finish()
}
