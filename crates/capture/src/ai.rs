//! `/i/v0/ai`: one AI event as a form with several parts, so that its large properties
//! come apart from the event. Anything that is wrong refuses the request with a text.

use std::net::IpAddr;
use std::sync::Arc;

use app_core::context::Context;
use app_core::event::{CapturedEvent, LogRecord as _};
use app_core::log::Stream;
use axum::Json;
use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::body::{self, Encoding, decompress, receive};
use crate::http::{self, Reject};
use crate::intake::Intake;
use crate::properties::{Properties, clean_id};
use crate::store;
use crate::timestamp::{Times, parse_sent_at};

/// Of the body, also when it is unpacked.
const MAX_BYTES: usize = 25 * 1024 * 1024;
const MAX_EVENT_PART: usize = 32 * 1024;
const MAX_PARTS: usize = 10;
/// PostHog's limits: 12 MB for AI events and 1 MB for others.
pub const MAX_EVENT: usize = 12_000_000;

pub async fn handle(context: Context, intake: Arc<Intake>, request: Request) -> Response {
    let (head, body) = request.into_parts();
    if http::is_mirrored(&head.headers) {
        body::discard(body, MAX_BYTES).await;
        return Reject::bad(http::MIRRORED).into_response();
    }
    let ip = http::client_ip(&context.config, &head);
    let project = token(&head.headers);
    let (log, clock) = (context.clone(), Arc::clone(&intake));
    let result = async {
        let received = receive(&intake, body, MAX_BYTES).await?;
        let now = intake.now();
        let stored = store::finish(async move {
            let _place = received.place;
            let token = token(&head.headers)?;
            let sent = received.buffer;
            let is_gzip = head
                .headers
                .get(header::CONTENT_ENCODING)
                .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"gzip"));
            let need = sent.as_slice().len() * if is_gzip { 10 } else { 3 };
            // Several of them could need much memory together, so they take turns.
            let work = move || {
                let text = match is_gzip {
                    true => decompress(Encoding::Gzip, &sent, MAX_BYTES)?,
                    false => sent,
                };
                let mut hold = text.hold().another();
                hold.grow(text.as_slice().len())?;
                Ok::<_, Reject>((Bytes::copy_from_slice(text.as_slice()), hold))
            };
            let done = store::compute(&intake, Some(need), work).await;
            let (text, _hold) = done.unwrap_or_else(|| Err(Reject::unavailable()))?;
            let (parts, accepted) = parts(&head.headers, text).await?;
            let record = record(&parts, token, ip, now)?;
            store::append(&context, Stream::Events, vec![record]).await?;
            Ok(Json(json!({ "accepted_parts": accepted })).into_response())
        });
        stored.await.unwrap_or_else(|| Err(Reject::unavailable()))
    };
    let result = result.await;
    let refused = |reject: &Reject| {
        let status = reject.status;
        let is_told = matches!(
            status,
            StatusCode::BAD_REQUEST | StatusCode::PAYLOAD_TOO_LARGE
        );
        let project = project.as_ref().ok().filter(|_| is_told)?;
        let reason = "ai_request_refused";
        store::notice(project, clock.now(), reason, "", &reject.text)
    };
    let notice = result.as_ref().err().and_then(refused);
    store::notify(&log, notice.into_iter().collect()).await;
    result.unwrap_or_else(|reject| reject.into_response())
}

fn token(headers: &HeaderMap) -> Result<String, Reject> {
    let value = headers.get(header::AUTHORIZATION);
    let token = value.and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "));
    let token = token
        .ok_or_else(|| Reject::token("send the project token as Authorization: Bearer <token>"))?;
    match http::token_problem(token) {
        Some(problem) => Err(Reject::token(format!("API key is not valid: {problem}"))),
        None => Ok(token.to_owned()),
    }
}

struct Parts {
    event: Bytes,
    properties: Option<Bytes>,
}

async fn parts(headers: &HeaderMap, body: Bytes) -> Result<(Parts, Vec<Value>), Reject> {
    let kind = headers.get(header::CONTENT_TYPE);
    let kind = kind.and_then(|value| value.to_str().ok()).unwrap_or("");
    if !kind.starts_with("multipart/form-data") {
        return Err(Reject::bad("Content-Type must be multipart/form-data"));
    }
    let boundary = multer::parse_boundary(kind)
        .map_err(|error| Reject::bad(format!("Invalid boundary in Content-Type: {error}")))?;
    let body = futures::stream::iter([Ok::<_, std::io::Error>(body)]);
    let mut form = multer::Multipart::new(body, boundary);
    let broken = |error| Reject::bad(format!("Multipart parsing failed: {error}"));
    let (mut event, mut properties, mut accepted) = (None, None, vec![]);
    while let Some(field) = form.next_field().await.map_err(broken)? {
        let name = field.name().unwrap_or("unknown").to_owned();
        let kind = field.content_type().map(ToString::to_string);
        let encoding = field.headers().get(header::CONTENT_ENCODING);
        let encoding = encoding
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        // Many empty parts would make an answer much larger than the request.
        if accepted.len() == MAX_PARTS {
            return Err(Reject::bad(format!("More than {MAX_PARTS} parts")));
        }
        match (&*name, &event) {
            ("event", Some(_)) => return Err(Reject::bad("Duplicate 'event' part found")),
            ("event", None) | ("event.properties", Some(_)) => {}
            (_, None) => {
                let text = format!("First part must be 'event', got '{name}'");
                return Err(Reject::bad(text));
            }
            _ => {
                let text = format!(
                    "Unknown multipart field: '{name}'. Expected 'event' or 'event.properties'"
                );
                return Err(Reject::bad(text));
            }
        }
        let data = field.bytes().await.map_err(broken)?;
        accepted.push(
            json!({"name": name, "length": data.len(), "content-type": kind,
            "content-encoding": encoding}),
        );
        if name == "event" {
            if data.len() > MAX_EVENT_PART {
                return Err(Reject::too_large(format_args!(
                    "{MAX_EVENT_PART} bytes in 'event'"
                )));
            }
            event = Some(data);
        } else {
            properties = Some(data);
        }
    }
    let missing = || Reject::bad("Missing required 'event' part in multipart data");
    let event = event.ok_or_else(missing)?;
    Ok((Parts { event, properties }, accepted))
}

#[derive(Deserialize)]
struct Event<'a> {
    event: Option<String>,
    distinct_id: Option<String>,
    uuid: Option<String>,
    timestamp: Option<String>,
    sent_at: Option<String>,
    #[serde(borrow)]
    properties: Option<&'a RawValue>,
}

/// Not read further: a list in place of a name can be as large as the event.
#[derive(Deserialize)]
struct Model<'a> {
    #[serde(borrow, rename = "$ai_model")]
    model: Option<&'a RawValue>,
}

fn record(
    parts: &Parts,
    token: String,
    ip: Option<IpAddr>,
    now: DateTime<Utc>,
) -> Result<Bytes, Reject> {
    let size = parts.event.len() + parts.properties.as_ref().map_or(0, Bytes::len);
    if size > MAX_EVENT {
        return Err(Reject::too_large(format_args!("{MAX_EVENT} bytes")));
    }
    let event: Event<'_> = serde_json::from_slice(&parts.event)
        .map_err(|error| Reject::bad(format!("Event part must be a JSON object: {error}")))?;
    let own;
    let properties = match (&parts.properties, event.properties) {
        (Some(_), Some(_)) => {
            let text = "Event cannot have both embedded properties and a separate \
                'event.properties' part";
            return Err(Reject::bad(text));
        }
        (Some(part), None) => {
            own = serde_json::from_slice::<&RawValue>(part)
                .map_err(|_| Reject::bad("Properties part must be valid JSON"))?;
            own
        }
        (None, Some(inside)) => inside,
        (None, None) => return Err(Reject::bad("Event missing 'properties' field")),
    };
    crate::json::check(properties.get(), 127)?;
    let name = event.event.unwrap_or_default();
    if !name.starts_with("$ai_") {
        let text = format!("Event name must start with '$ai_', got '{name}'");
        return Err(Reject::bad(text));
    }
    let id = event.distinct_id.unwrap_or_default();
    if id.trim().is_empty() {
        return Err(Reject::bad("distinct_id cannot be empty"));
    }
    let model: Model<'_> = serde_json::from_str(properties.get())
        .map_err(|_| Reject::bad("Event properties must be an object"))?;
    let model = model.model.map_or("", RawValue::get);
    if !model.starts_with('"') || model == "\"\"" {
        return Err(Reject::bad("Event properties must contain '$ai_model'"));
    }
    let uuid = event
        .uuid
        .ok_or_else(|| Reject::bad("Event UUID is required"))?;
    let uuid: Uuid = uuid
        .parse()
        .map_err(|error| Reject::bad(format!("Invalid UUID format: {error}")))?;

    let known = Properties::read(Some(properties));
    let skewed = known.ignore_sent_at.is_none_or(|raw| raw.get() != "true");
    let sent_at = event.sent_at.as_deref().and_then(parse_sent_at);
    let timestamp = Times {
        timestamp: event.timestamp.as_deref(),
        offset: None,
        sent_at: sent_at.filter(|_| skewed),
        now,
    }
    .resolve();
    let event = CapturedEvent {
        token,
        uuid,
        event: name,
        distinct_id: clean_id(&id),
        timestamp,
        received_at: now,
        sent_at,
        ip: ip.filter(|_| !known.capture_internal),
        historical_migration: false,
        skip_person_processing: false,
        properties: properties.to_owned(),
    };
    event.encode().map_err(|_| Reject {
        status: StatusCode::BAD_REQUEST,
        text: "invalid event could not be processed".into(),
    })
}
