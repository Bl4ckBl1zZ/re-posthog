//! `/s`: session recordings. One request becomes one record, and its first event
//! decides for all. See `docs/compat/sdk/replay.md`.

use std::borrow::Cow;
use std::sync::Arc;

use app_core::context::Context;
use app_core::event::{CapturedReplay, LogRecord as _};
use app_core::log::Stream;
use axum::extract::Request;
use axum::response::{IntoResponse as _, Response};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::body::{self, Buffer, Encoding, Format, receive};
use crate::fields::{self, Fields, Node, ParseError};
use crate::http::{self, Reject};
use crate::intake::{Hold, Intake, MAX_EVENTS};
use crate::json;
use crate::payload::{self, Query};
use crate::properties::{clean_id, id_text, new_uuid};
use crate::store;
use crate::timestamp::{Times, parse_sent_at};
use crate::v0::DECODED_BYTES;

const SENT_BYTES: usize = 25 * 1024 * 1024;
/// posthog-js can nest 100 levels of a page, and each needs two of JSON.
const MAX_DEPTH: usize = 256;
/// PostHog's limit, in bytes. Consumers write it in front of every item.
const MAX_WINDOW_ID: usize = 1024;
/// PostHog's limit for the items of one record.
const MAX_ITEMS: usize = 100_000;
/// Characters of other texts about the recording. Longer ones are cut.
const MAX_TEXT: usize = 200;

#[derive(Default, Deserialize)]
struct Properties<'a> {
    #[serde(borrow, rename = "$session_id")]
    session_id: Option<&'a RawValue>,
    #[serde(borrow, rename = "$window_id")]
    window_id: Option<&'a RawValue>,
    #[serde(borrow, rename = "$snapshot_data")]
    snapshot_data: Option<&'a RawValue>,
    #[serde(borrow, rename = "$snapshot_source")]
    snapshot_source: Option<&'a RawValue>,
    #[serde(borrow, rename = "$snapshot_host")]
    snapshot_host: Option<&'a RawValue>,
    #[serde(rename = "$lib")]
    lib: Option<String>,
    #[serde(rename = "$cookieless_mode")]
    _cookieless_mode: Option<bool>,
    #[serde(rename = "$ignore_sent_at")]
    ignore_sent_at: Option<bool>,
    #[serde(borrow)]
    distinct_id: Option<&'a RawValue>,
    token: Option<String>,
}

struct Source {
    now: DateTime<Utc>,
    sent_at: Option<DateTime<Utc>>,
    /// From the user agent, for SDKs that do not send `$lib`.
    library: String,
}

pub async fn handle(context: Context, intake: Arc<Intake>, request: Request) -> Response {
    let (head, body) = request.into_parts();
    let query = Query::parse(head.uri.query());
    let beacon = query.beacon;
    if http::is_mirrored(&head.headers) {
        body::discard(body, SENT_BYTES).await;
        return Reject::bad(http::MIRRORED).into_response();
    }

    let result = async {
        let format = if payload::may_stream(&head.headers, &query) {
            Format::Detect
        } else {
            Format::Is(Encoding::Identity)
        };
        let mut received = receive(&intake, body, format, SENT_BYTES, DECODED_BYTES).await?;
        let agent = http::user_agent(&head.headers).unwrap_or_default();
        let name = agent
            .split('/')
            .next()
            .filter(|name| name.contains("posthog"));
        let source = Source {
            now: intake.now(),
            sent_at: query.sent_at,
            library: name.unwrap_or("web").to_owned(),
        };
        let place = received.place.take();
        let stored = store::finish(async move {
            let _place = place;
            let size = received.buffer.as_slice().len();
            let wrapped = !payload::is_json(received.buffer.as_slice());
            let work = move || {
                let text = payload::decode(received, &head.headers, &query, DECODED_BYTES, false)?;
                record(text, &source)
            };
            let done = store::compute(&intake, size, wrapped, work).await;
            let (record, _hold) = done.unwrap_or_else(|| Err(Reject::unavailable()))?;
            store::append(&context, Stream::Replay, vec![record]).await?;
            Ok(http::ok(beacon))
        });
        stored.await.unwrap_or_else(|| Err(Reject::unavailable()))
    };
    result.await.unwrap_or_else(|reject| reject.into_response())
}

fn record(text: Buffer, source: &Source) -> Result<(Bytes, Hold), Reject> {
    let mut hold = text.hold().another();
    // For the items, and for the record, which can have twice the capacity it needs.
    hold.grow(text.as_slice().len() * 3)?;
    let mut nodes = text.hold().another();
    let json = std::str::from_utf8(text.as_slice())
        .map_err(|_| Reject::decode("invalid UTF8 in request payload"))?;
    json::check(json, MAX_DEPTH)?;
    let root = fields::parse(json, &mut nodes).map_err(|error| match error {
        ParseError::TooManyEvents => Reject::too_large(format_args!("over {MAX_EVENTS} events")),
        ParseError::Refused(refused) => refused.into(),
        ParseError::Json(error) => error.into(),
    })?;
    let replay = captured(&root, source)?;
    drop(root);
    drop(text);
    let record = replay.encode();
    let record = record.map_err(|_| Reject::bad("invalid event could not be processed"))?;
    Ok((record, hold))
}

fn captured(root: &Node<'_>, source: &Source) -> Result<CapturedReplay, Reject> {
    let no_shape = || {
        let what = "data did not match any variant of untagged enum RecordingPayload";
        Reject::bad(format!("failed to parse request: {what}"))
    };
    let events = match root {
        Node::Array(nodes) => fields::events(nodes, Fields::recording),
        Node::Object(object) => object.recording().map(|event| vec![event]),
        Node::Other => Err(()),
    }
    .map_err(|()| no_shape())?;
    // All of them, so that a bad one refuses the request before anything else does.
    let mut items = Vec::with_capacity(events.len());
    let mut first = None;
    for event in &events {
        let properties = match event.properties {
            Some(object) => serde_json::from_str(object.get()).map_err(|_| no_shape())?,
            None => Properties::default(),
        };
        items.push(properties.snapshot_data);
        first = first.or(Some((event, properties)));
    }
    let Some((event, properties)) = first else {
        return Err(Reject::bad("request holds no event"));
    };

    let token = event.token.as_deref().or(properties.token.as_deref());
    let token = token.ok_or_else(|| Reject::token("event submitted without an api_key"))?;
    if let Some(problem) = http::token_problem(token) {
        return Err(Reject::token(format!("API key is not valid: {problem}")));
    }
    let id = id_text(event.distinct_id).or_else(|| id_text(properties.distinct_id));
    let Some(id) = id.filter(|id| !id.is_empty()) else {
        return Err(Reject::bad("event submitted without a distinct_id"));
    };
    let Some(session_id) = present(properties.session_id) else {
        return Err(Reject::bad("replay event submitted without session id"));
    };
    let is_valid = |id: &Cow<'_, str>| {
        id.len() <= 70 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    let session_id = json::string(session_id).filter(is_valid);
    let session_id =
        session_id.ok_or_else(|| Reject::bad("replay event has invalid session id"))?;
    let session_id = if session_id.len() == 36 && Uuid::parse_str(&session_id).is_ok() {
        session_id.to_ascii_lowercase()
    } else {
        session_id.into_owned()
    };
    let items = joined(&items)?;

    let from_event = event.sent_at.as_deref().and_then(parse_sent_at);
    let sent_at = from_event.or(source.sent_at);
    let ignored = properties.ignore_sent_at == Some(true);
    let uuid = event.uuid.unwrap_or_else(|| {
        new_uuid(
            Times {
                timestamp: event.timestamp.as_deref(),
                offset: event.offset,
                sent_at: sent_at.filter(|_| !ignored),
                now: source.now,
            }
            .resolve(),
        )
    });
    let window_id = match id_text(properties.window_id) {
        Some(id) if id.len() > MAX_WINDOW_ID => {
            let text = format!("replay event has a window id of over {MAX_WINDOW_ID} bytes");
            return Err(Reject::bad(text));
        }
        Some(id) => id.into_owned(),
        None => session_id.clone(),
    };
    let cut = |text: Cow<'_, str>| text.chars().take(MAX_TEXT).collect::<String>();
    let host = present(properties.snapshot_host).and_then(json::string);
    Ok(CapturedReplay {
        token: token.to_owned(),
        uuid,
        distinct_id: clean_id(&id),
        window_id,
        session_id,
        received_at: source.now,
        sent_at,
        snapshot_source: id_text(properties.snapshot_source).map_or_else(|| "web".into(), cut),
        library: cut(properties
            .lib
            .map_or(source.library.as_str().into(), Cow::Owned)),
        host: host.map(cut),
        items,
    })
}

fn present(raw: Option<&RawValue>) -> Option<&RawValue> {
    raw.filter(|raw| !json::is_null(raw))
}

/// The items of all events as one array, with their bytes unchanged.
fn joined(data: &[Option<&RawValue>]) -> Result<Box<RawValue>, Reject> {
    let missing = || Reject::bad("replay event submitted without snapshot data");
    let (mut size, mut count) = (2, 0);
    for data in data {
        let data = present(*data).ok_or_else(missing)?;
        if !data.get().starts_with(['[', '{']) {
            return Err(missing());
        }
        size += data.get().len();
        count += json::items(data);
        if count > MAX_ITEMS {
            return Err(Reject::too_large(format_args!("over {MAX_ITEMS} items")));
        }
    }
    if let [Some(only)] = data
        && only.get().starts_with('[')
    {
        return Ok((*only).to_owned());
    }
    let mut text = String::with_capacity(size);
    text.push('[');
    for data in data.iter().flatten() {
        let data = data.get();
        let items = match data.strip_prefix('[') {
            Some(inner) => inner.strip_suffix(']').unwrap_or(inner).trim(),
            None => data,
        };
        if !items.is_empty() {
            if text.len() > 1 {
                text.push(',');
            }
            text.push_str(items);
        }
    }
    text.push(']');
    Ok(RawValue::from_string(text)?)
}
