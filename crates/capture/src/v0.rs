//! `/e`, `/i/v0/e`, `/batch`, `/capture`, `/track` and `/engage`. One bad event refuses
//! the whole request. See `docs/compat/sdk/capture-v0.md`.

use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::Arc;

use app_core::context::Context;
use app_core::event::{CapturedEvent, LogRecord as _};
use app_core::log::Stream;
use axum::extract::Request;
use axum::response::{IntoResponse as _, Response};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde_json::value::RawValue;

use crate::body::{self, Buffer, receive};
use crate::fields::{self, Event, Fields, Node, ParseError};
use crate::http::{self, Reject};
use crate::intake::{Hold, Intake, MAX_EVENTS};
use crate::json::{self, Object};
use crate::payload::{self, Payload, Query};
use crate::properties::{Properties, clean_id, derived_uuid, id_text, is_too_big, new_uuid};
use crate::store;
use crate::timestamp::{Times, parse_sent_at};

const SENT_BYTES: usize = 20 * 1024 * 1024;
pub const DECODED_BYTES: usize = 25 * 1024 * 1024;
/// serde_json's limit, which PostHog has too.
const MAX_DEPTH: usize = 127;

#[derive(Debug, Clone, Copy, Default)]
pub struct Path {
    /// Accepts base64 inside of the other encodings.
    pub unwrap_twice: bool,
    /// Accepts events without a name.
    pub engage: bool,
    /// Accepts only AI events, also over 1 MB.
    pub large_ai: bool,
}

pub async fn handle(
    context: Context,
    intake: Arc<Intake>,
    path: Path,
    request: Request,
) -> Response {
    let (head, body) = request.into_parts();
    let query = Query::parse(head.uri.query());
    let beacon = query.beacon;
    let ip = http::client_ip(&context.config, &head);
    if http::is_mirrored(&head.headers) {
        body::discard(body, SENT_BYTES).await;
        return Reject::bad(http::MIRRORED).into_response();
    }

    let result = async {
        let received = receive(&intake, body, SENT_BYTES).await?;
        let now = intake.now();
        let stored = store::finish(async move {
            let _place = received.place;
            let payload = Payload::new(received.buffer, &head.headers, &query, path.unwrap_twice)?;
            let need = payload.size.map(store::events_need);
            let work = move || {
                let twice = path.unwrap_twice;
                let text = payload::decode(payload, &head.headers, &query, DECODED_BYTES, twice)?;
                let source = Source {
                    now,
                    ip,
                    sent_at: query.sent_at,
                    large_ai: path.large_ai,
                };
                records(text, &source, path)
            };
            let done = store::compute(&intake, need, work).await;
            let Some(records) = done.unwrap_or_else(|| Err(Reject::unavailable()))? else {
                return Ok(http::ok(false));
            };
            store::append(&context, Stream::Events, records.records).await?;
            store::notify(&context, records.notices).await;
            if let Some(reject) = records.refused {
                return Err(reject);
            }
            if records.is_too_big {
                return Err(Reject::too_large("an event is over 1000000 bytes"));
            }
            Ok(http::ok(beacon))
        });
        stored.await.unwrap_or_else(|| Err(Reject::unavailable()))
    };
    result.await.unwrap_or_else(|reject| reject.into_response())
}

struct Source {
    now: DateTime<Utc>,
    ip: Option<IpAddr>,
    /// From the query.
    sent_at: Option<DateTime<Utc>>,
    large_ai: bool,
}

struct Batch<'a> {
    token: String,
    historical_migration: bool,
    sent_at: Option<DateTime<Utc>>,
    events: Vec<Event<'a>>,
}

struct Records {
    records: Vec<Bytes>,
    /// Some events were left out. The others are stored all the same, since not every
    /// SDK splits a batch and tries again after 413. PostHog stores only those before
    /// the first one that is too big.
    is_too_big: bool,
    /// The whole batch, which has AI events.
    refused: Option<Reject>,
    notices: Vec<Bytes>,
    _hold: Hold,
}

/// `None` if there is nothing to store, and that is fine.
fn records(text: Buffer, source: &Source, path: Path) -> Result<Option<Records>, Reject> {
    let mut nodes = text.hold().another();
    let json = std::str::from_utf8(text.as_slice())
        .map_err(|_| Reject::decode("invalid UTF8 in request payload"))?;
    json::check(json, MAX_DEPTH)?;
    let root = fields::parse(json, &mut nodes).map_err(|error| match error {
        ParseError::TooManyEvents => Reject::too_large(format_args!("over {MAX_EVENTS} events")),
        ParseError::Refused(refused) => refused.into(),
        ParseError::Json(error) => error.into(),
    })?;
    let Some(batch) = read_batch(&root, source, path)? else {
        return Ok(None);
    };

    let mut hold = text.hold().another();
    let mut records = Vec::with_capacity(batch.events.len());
    let mut is_too_big = false;
    let mut notices = vec![];
    for event in &batch.events {
        let name = event.name.as_deref().unwrap_or_default();
        let notice =
            |reason, name, text: &str| store::notice(&batch.token, source.now, reason, name, text);
        let events = match captured(event, &batch, source) {
            Ok(Some(events)) => events,
            Ok(None) => {
                is_too_big = true;
                notices.extend(notice("event_too_big", name, ""));
                continue;
            }
            Err(reject) => {
                let mut names = batch
                    .events
                    .iter()
                    .filter_map(|event| event.name.as_deref());
                if !source.large_ai && !names.any(|name| name.starts_with("$ai_")) {
                    return Err(reject);
                }
                // PostHog stores nothing of such a batch.
                return Ok(Some(Records {
                    records: vec![],
                    is_too_big: false,
                    notices: notice("ai_request_refused", name, &reject.text)
                        .into_iter()
                        .collect(),
                    refused: Some(reject),
                    _hold: hold,
                }));
            }
        };
        for event in events.into_iter().flatten() {
            let record = event
                .encode()
                .map_err(|_| Reject::bad("invalid event could not be processed"))?;
            hold.grow(store::memory(&record))?;
            records.push(record);
        }
    }
    Ok(Some(Records {
        records,
        is_too_big,
        refused: None,
        notices,
        _hold: hold,
    }))
}

/// Takes the first of PostHog's shapes that fits: array, batch, event, engage.
fn read_batch<'a>(
    root: &Node<'a>,
    source: &Source,
    path: Path,
) -> Result<Option<Batch<'a>>, Reject> {
    let no_shape = || {
        let what = "data did not match any variant of untagged enum RawRequest";
        Reject::bad(format!("failed to parse request: {what}"))
    };
    let mut batch = Batch {
        token: String::new(),
        historical_migration: false,
        sent_at: source.sent_at,
        events: Vec::new(),
    };
    let mut token = None;
    match root {
        Node::Array(nodes) => {
            batch.events = fields::events(nodes, Fields::event).map_err(|()| no_shape())?;
        }
        Node::Object(object) => {
            if let Ok(sent) = object.batch() {
                token = Some(sent.token.into_owned());
                batch.historical_migration = sent.historical_migration;
                batch.sent_at = sent
                    .sent_at
                    .as_deref()
                    .and_then(parse_sent_at)
                    .or(batch.sent_at);
                batch.events = sent.events;
            } else if let Ok(event) = object.event() {
                batch.events.push(event);
            } else {
                let mut event = object.engage().map_err(|()| no_shape())?;
                if !path.engage {
                    let what = "non-engage request missing event name attribute";
                    let text = format!("failed to hydrate events from request: {what}");
                    return Err(Reject::bad(text));
                }
                event.name = Some("$identify".into());
                batch.events.push(event);
            }
        }
        Node::Other => return Err(no_shape()),
    }

    if batch.events.is_empty() {
        return Err(Reject::bad("request holds no event"));
    }
    batch
        .events
        .retain(|event| event.name.as_deref() != Some("$performance_event"));
    if batch.events.is_empty() {
        return Ok(None);
    }
    batch.token = match token {
        Some(token) => token,
        None => common_token(&batch.events)?,
    };
    match http::token_problem(&batch.token) {
        Some(problem) => Err(Reject::token(format!("API key is not valid: {problem}"))),
        None => Ok(Some(batch)),
    }
}

fn common_token(events: &[Event<'_>]) -> Result<String, Reject> {
    let mut tokens = HashSet::new();
    for event in events {
        let token = event.token.as_deref().map(str::to_owned).or_else(|| {
            let properties = Properties::read(event.properties);
            properties
                .token
                .and_then(json::string)
                .map(|token| token.into_owned())
        });
        tokens.extend(token);
        if tokens.len() > 1 {
            let text = "batch submitted with inconsistent api_key values";
            return Err(Reject::token(text));
        }
    }
    let token = tokens.into_iter().next();
    token.ok_or_else(|| Reject::token("event submitted without an api_key"))
}

fn is_true(raw: Option<&RawValue>) -> bool {
    raw.is_some_and(|raw| raw.get() == "true")
}

/// The event, and a second one with its heatmap data if it has any. `None` if it is too
/// big.
fn captured(
    event: &Event<'_>,
    batch: &Batch<'_>,
    source: &Source,
) -> Result<Option<[Option<CapturedEvent>; 2]>, Reject> {
    let name = event.name.as_deref().unwrap_or_default();
    if name.is_empty() {
        return Err(Reject::bad("event submitted with an empty event name"));
    }
    if source.large_ai && !name.starts_with("$ai_") {
        let text = format!("Event name must start with '$ai_', got '{name}'");
        return Err(Reject::bad(text));
    }
    let properties = Properties::read(event.properties);
    let id = id_text(event.distinct_id).or_else(|| id_text(properties.distinct_id));
    let Some(id) = id.filter(|id| !id.trim().is_empty()) else {
        return Err(Reject::bad("event submitted without a distinct_id"));
    };
    let is_boolean = |raw: &RawValue| matches!(raw.get(), "true" | "false");
    if !properties.cookieless_mode.is_none_or(is_boolean) {
        let text = "event submitted with invalid cookieless mode";
        return Err(Reject::bad(text));
    }
    // Checked before anything is copied.
    let parts = [event.properties, event.set, event.set_once];
    let parts = parts.iter().flatten();
    let size = parts.map(|raw| json::wire_size(raw.get(), true)).sum();
    let id = clean_id(&id);
    let is_allowed = source.large_ai && size <= crate::ai::MAX_EVENT;
    if !is_allowed && is_too_big(&batch.token, name, &id, size) {
        return Ok(None);
    }
    let skewed = !is_true(properties.ignore_sent_at);
    let timestamp = Times {
        timestamp: event.timestamp.as_deref(),
        offset: event.offset,
        sent_at: batch.sent_at.filter(|_| skewed),
        now: source.now,
    }
    .resolve();
    let uuid = event.uuid.unwrap_or_else(|| new_uuid(timestamp));
    let local = std::net::Ipv4Addr::LOCALHOST.into();

    let heatmap = properties.has_heatmap() && name != "$$heatmap";
    let invalid = |_| Reject::bad("invalid event could not be processed");
    let captured = CapturedEvent {
        token: batch.token.clone(),
        uuid,
        event: name.to_owned(),
        distinct_id: id,
        timestamp,
        received_at: source.now,
        sent_at: batch.sent_at,
        ip: if properties.capture_internal {
            Some(local)
        } else {
            source.ip
        },
        historical_migration: batch.historical_migration,
        skip_person_processing: false,
        properties: merged(event, &properties, heatmap).map_err(invalid)?,
    };
    let second = match event.properties.filter(|_| heatmap) {
        Some(object) => Some(CapturedEvent {
            uuid: derived_uuid(uuid, "$$heatmap", timestamp),
            event: "$$heatmap".into(),
            properties: heatmap_properties(object).map_err(invalid)?,
            ..captured.clone()
        }),
        None => None,
    };
    Ok(Some([Some(captured), second]))
}

/// Moves `$set` and `$set_once` of the event into the properties, and drops heatmap
/// data if it goes to an event of its own.
fn merged(
    event: &Event<'_>,
    properties: &Properties<'_>,
    heatmap: bool,
) -> Result<Box<RawValue>, serde_json::Error> {
    let Some(object) = event.properties else {
        let mut object = Object::with_capacity(64);
        for (key, value) in [("\"$set\"", event.set), ("\"$set_once\"", event.set_once)] {
            if let Some(value) = value {
                object.entry(key, value.get());
            }
        }
        return object.finish();
    };
    if event.set.is_none() && event.set_once.is_none() && !heatmap {
        return Ok(object.to_owned());
    }
    let length = |raw: Option<&RawValue>| raw.map_or(0, |raw| raw.get().len() + 16);
    let more = length(event.set) + length(event.set_once);
    let mut copy = Object::copy(object, more, |key| match key {
        "$set" => event.set.is_some(),
        "$set_once" => event.set_once.is_some(),
        "$heatmap_data" => heatmap,
        _ => false,
    });
    for (key, inner, root) in [
        ("\"$set\"", properties.set, event.set),
        ("\"$set_once\"", properties.set_once, event.set_once),
    ] {
        match (inner, root) {
            (Some(inner), Some(root)) => copy.entry(key, json::merge(inner, root)?.get()),
            (None, Some(root)) => copy.entry(key, root.get()),
            _ => {}
        }
    }
    copy.finish()
}

fn heatmap_properties(object: &RawValue) -> Result<Box<RawValue>, serde_json::Error> {
    const KEPT: [&str; 13] = [
        "$heatmap_data",
        "$viewport_height",
        "$viewport_width",
        "$session_id",
        "$prev_pageview_pathname",
        "$prev_pageview_max_scroll",
        "$current_url",
        "$raw_user_agent",
        "$ip",
        "$host",
        "$timezone",
        "$cookieless_extra",
        "$cookieless_mode",
    ];
    Object::copy(object, 0, |key| !KEPT.contains(&key)).finish()
}
