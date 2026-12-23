//! SDK intake, as in docs/compat/sdk/capture-v0.md, capture-v1.md and replay.md.
//! Left out: lz64, brotli, zstd, deflate and rare malformed input.

use std::collections::HashMap;
use std::io::Read;
use std::net::SocketAddr;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, OriginalUri, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::{Shared, log};

#[derive(Serialize, Deserialize)]
pub struct Event {
    pub token: String,
    pub uuid: Uuid,
    pub event: String,
    pub distinct_id: String,
    pub timestamp: DateTime<Utc>,
    pub received_at: DateTime<Utc>,
    pub ip: String,
    pub properties: Map<String, Value>,
}

#[derive(Serialize, Deserialize)]
pub struct Replay {
    pub token: String,
    pub uuid: Uuid,
    pub distinct_id: String,
    pub session_id: String,
    pub window_id: String,
    pub received_at: DateTime<Utc>,
    pub items: Value,
}

#[derive(Serialize, Deserialize)]
pub enum Record {
    Event(Event),
    Replay(Replay),
}

type Refused = (StatusCode, String);

fn bad(text: impl Into<String>) -> Refused {
    (StatusCode::BAD_REQUEST, text.into())
}

fn unauthorized(text: &str) -> Refused {
    (StatusCode::UNAUTHORIZED, text.into())
}

pub fn gunzip(data: &[u8]) -> Result<Vec<u8>, Refused> {
    let mut out = Vec::new();
    let reader = flate2::read::MultiGzDecoder::new(data);
    let read = reader.take(26_214_401).read_to_end(&mut out);
    match read {
        Ok(size) if size > 26_214_400 => Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            "maximum event size exceeded".into(),
        )),
        Ok(_) => Ok(out),
        Err(error) => Err(bad(format!("failed to decode request: {error}"))),
    }
}

fn unbase64(data: &[u8]) -> Option<Vec<u8>> {
    let strict = |byte: &u8| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=');
    let likely =
        !data.is_empty() && data.len().is_multiple_of(4) && data.iter().take(128).all(strict);
    likely.then(|| STANDARD.decode(data).ok()).flatten()
}

pub fn decode(
    query: &HashMap<String, String>,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Value, Refused> {
    let mut data = match query.get("data") {
        Some(data) if !data.is_empty() => data.replace(' ', "+").into_bytes(),
        _ => body.to_vec(),
    };
    if data.is_empty() {
        return Err(bad("request missing data payload"));
    }
    let kind = headers
        .get("content-type")
        .and_then(|value| value.to_str().ok());
    if kind == Some("application/x-www-form-urlencoded")
        && data.windows(5).take(128).any(|part| part == b"data=")
    {
        data = form_field(&data, "data")
            .ok_or_else(|| bad("expected form data in POST request payload"))?;
    }
    for _ in 0..2 {
        if data.starts_with(&[0x1f, 0x8b]) {
            data = gunzip(&data)?;
        }
        match unbase64(&data) {
            Some(decoded) => data = decoded,
            None => break,
        }
    }
    serde_json::from_slice(&data).map_err(|error| bad(format!("failed to parse request: {error}")))
}

fn form_field(data: &[u8], wanted: &str) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(data).ok()?;
    let value = text
        .split('&')
        .find_map(|pair| pair.strip_prefix(wanted)?.strip_prefix('='))?;
    let mut out = Vec::with_capacity(value.len());
    let mut bytes = value.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            // Base64 that was not escaped.
            b'+' | b' ' => out.push(b'+'),
            b'%' => {
                let high = char::from(bytes.next()?).to_digit(16)?;
                let low = char::from(bytes.next()?).to_digit(16)?;
                out.push((high * 16 + low) as u8);
            }
            other => out.push(other),
        }
    }
    Some(out)
}

fn take_text(object: &mut Map<String, Value>, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| match object.remove(*name)? {
        Value::String(text) => Some(text),
        Value::Null => None,
        other => Some(other.to_string()),
    })
}

fn check_token(token: Option<String>) -> Result<String, Refused> {
    let token = token.ok_or_else(|| unauthorized("event submitted without an api_key"))?;
    let secret = ["phx_", "phs_", "pha_", "phr_"]
        .iter()
        .any(|prefix| token.starts_with(prefix));
    if token.is_empty() || token.len() > 64 || !token.is_ascii() || secret {
        return Err(unauthorized("API key is not valid"));
    }
    Ok(token)
}

fn parse_time(text: &str) -> Option<DateTime<Utc>> {
    let zoned = DateTime::parse_from_rfc3339(text).ok()?;
    Some(zoned.to_utc())
}

/// Corrects the client's clock, and refuses the far future.
fn correct(
    at: Option<DateTime<Utc>>,
    sent: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> DateTime<Utc> {
    let at = match (at, sent) {
        (Some(at), Some(sent)) => now + (at - sent),
        (Some(at), None) => at,
        (None, _) => now,
    };
    if at > now + TimeDelta::hours(23) {
        now
    } else {
        at
    }
}

fn address(headers: &HeaderMap, peer: SocketAddr) -> String {
    let forwarded = headers
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok());
    let first = forwarded.and_then(|all| all.split(',').next());
    first.map_or_else(|| peer.ip().to_string(), |text| text.trim().to_owned())
}

/// Refuses when too much is open, before the body is read: otherwise the bodies of
/// refused requests fill the memory in an overload.
pub async fn admit(State(app): State<Shared>, request: Request, next: Next) -> Response {
    match app.open.try_acquire() {
        Ok(_permit) => next.run(request).await,
        Err(_) => shed(&app),
    }
}

fn shed(app: &Shared) -> Response {
    let status = match app.faults.status_429 {
        true => StatusCode::TOO_MANY_REQUESTS,
        false => StatusCode::SERVICE_UNAVAILABLE,
    };
    (
        status,
        [("retry-after", "1")],
        "transient error, please retry",
    )
        .into_response()
}

async fn store(app: &Shared, records: &[Record]) -> bool {
    let mut frames = Vec::new();
    for record in records {
        // Serialising these types cannot fail.
        log::frame(&mut frames, &serde_json::to_vec(record).unwrap_or_default());
    }
    app.faults.leak(records.len());
    if app.faults.wait_for_postgres {
        let _ = sqlx::query("SELECT 1").execute(&app.postgres).await;
    }
    app.log.append(frames).await.is_ok()
}

pub async fn v0(
    State(app): State<Shared>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let engage = uri.path().starts_with("/engage");
    match v0_events(&query, &headers, &body, engage, address(&headers, peer)) {
        Err(refused) => refused.into_response(),
        Ok(events) => {
            if !store(&app, &events).await {
                return shed(&app);
            }
            if query.get("beacon").is_some_and(|value| value == "1") {
                return StatusCode::NO_CONTENT.into_response();
            }
            Json(json!({"status": "Ok"})).into_response()
        }
    }
}

fn v0_events(
    query: &HashMap<String, String>,
    headers: &HeaderMap,
    body: &[u8],
    engage: bool,
    ip: String,
) -> Result<Vec<Record>, Refused> {
    let now = Utc::now();
    let clock = query.get("_").or_else(|| query.get("sent_at"));
    let mut sent = clock.and_then(|text| DateTime::from_timestamp_millis(text.parse().ok()?));
    let (mut token, events) = match decode(query, headers, body)? {
        Value::Array(events) => (None, events),
        Value::Object(mut root) if root.get("batch").is_some_and(Value::is_array) => {
            let at = take_text(&mut root, &["sent_at"]);
            sent = at.and_then(|text| parse_time(&text)).or(sent);
            let token = take_text(&mut root, &["api_key", "token"]);
            let Some(Value::Array(events)) = root.remove("batch") else {
                unreachable!()
            };
            (Some(check_token(token)?), events)
        }
        one @ Value::Object(_) => (None, vec![one]),
        _ => return Err(bad("failed to hydrate events from request")),
    };
    if events.is_empty() {
        return Err(bad("request holds no event"));
    }
    let batch = token.is_some();
    let mut out = Vec::with_capacity(events.len());
    for event in events {
        let Value::Object(mut event) = event else {
            return Err(bad("failed to hydrate events from request"));
        };
        let mut properties = match event.remove("properties") {
            Some(Value::Object(properties)) => properties,
            None => Map::new(),
            Some(_) => return Err(bad("failed to parse request: properties")),
        };
        for name in ["$set", "$set_once"] {
            merge(&mut properties, name, event.remove(name));
        }
        if !batch {
            let in_properties = properties
                .get("token")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let own = take_text(&mut event, &["token", "$token", "api_key"]).or(in_properties);
            let own = check_token(own)?;
            if token.get_or_insert_with(|| own.clone()) != &own {
                return Err(unauthorized(
                    "batch submitted with inconsistent api_key values",
                ));
            }
        }
        let name = match event.remove("event") {
            Some(Value::String(name)) => name,
            _ if engage => "$identify".into(),
            _ => return Err(bad("failed to hydrate events from request")),
        };
        if name.is_empty() {
            return Err(bad("event submitted with an empty event name"));
        }
        let distinct_id = take_text(&mut event, &["distinct_id", "$distinct_id"])
            .or_else(|| match properties.get("distinct_id")? {
                Value::String(text) => Some(text.clone()),
                Value::Null => None,
                other => Some(other.to_string()),
            })
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| bad("event submitted without a distinct_id"))?;
        let uuid = match take_text(&mut event, &["uuid"]).as_deref() {
            None | Some("") => Uuid::now_v7(),
            Some(text) => text
                .parse()
                .map_err(|_| bad("failed to parse request: uuid"))?,
        };
        let ignore = properties.get("$ignore_sent_at") == Some(&true.into());
        let timestamp = match event.get("offset").and_then(Value::as_i64) {
            Some(offset) if !event.contains_key("timestamp") => {
                now - TimeDelta::milliseconds(offset)
            }
            _ => {
                let at = take_text(&mut event, &["timestamp"]).and_then(|text| parse_time(&text));
                correct(at, sent.filter(|_| !ignore), now)
            }
        };
        out.push(Record::Event(Event {
            token: token.clone().unwrap_or_default(),
            uuid,
            event: name.chars().take(200).collect(),
            distinct_id: distinct_id
                .replace('\0', "\u{fffd}")
                .chars()
                .take(200)
                .collect(),
            timestamp,
            received_at: now,
            ip: ip.clone(),
            properties,
        }));
    }
    Ok(out)
}

/// The root wins over the same key inside the properties.
fn merge(properties: &mut Map<String, Value>, name: &str, root: Option<Value>) {
    let Some(Value::Object(root)) = root else {
        return;
    };
    match properties.entry(name).or_insert_with(|| json!({})) {
        Value::Object(inner) => inner.extend(root),
        other => *other = root.into(),
    }
}

fn v1_error(status: StatusCode, code: &str) -> Response {
    let body = json!({"error": code, "error_description": code, "error_uri": ""});
    (status, Json(body)).into_response()
}

pub async fn v1(
    State(app): State<Shared>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let Some(authorization) = text("authorization") else {
        return v1_error(StatusCode::UNAUTHORIZED, "missing_authorization");
    };
    let Ok(token) = check_token(authorization.strip_prefix("Bearer ").map(str::to_owned)) else {
        return v1_error(StatusCode::UNAUTHORIZED, "invalid_api_token");
    };
    let sent = text("posthog-request-timestamp").and_then(parse_time);
    let attempt = text("posthog-attempt").and_then(|text| text.parse::<u32>().ok());
    let request = text("posthog-request-id").and_then(|text| text.parse::<Uuid>().ok());
    let (Some(sent), Some(_), Some(request), Some(_)) =
        (sent, attempt, request, text("posthog-sdk-info"))
    else {
        return v1_error(StatusCode::BAD_REQUEST, "missing_required_headers");
    };
    let data = match text("content-encoding") {
        None => body.to_vec(),
        Some("gzip") => match gunzip(&body) {
            Ok(data) => data,
            Err(_) => return v1_error(StatusCode::BAD_REQUEST, "request_decoding_error"),
        },
        Some(_) => return v1_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_encoding"),
    };
    let Some((records, results)) = v1_events(&data, &token, sent, &address(&headers, peer)) else {
        return v1_error(StatusCode::BAD_REQUEST, "request_parsing_error");
    };
    if !store(&app, &records).await {
        return shed(&app);
    }
    let echo = [("posthog-request-id", request.to_string())];
    (echo, Json(json!({"results": results}))).into_response()
}

fn v1_events(
    data: &[u8],
    token: &str,
    sent: DateTime<Utc>,
    ip: &str,
) -> Option<(Vec<Record>, Map<String, Value>)> {
    let now = Utc::now();
    let mut root: Value = serde_json::from_slice(data).ok()?;
    root.get("created_at")?.as_str()?;
    let Value::Array(events) = root.get_mut("batch")?.take() else {
        return None;
    };
    let (mut records, mut results) = (Vec::with_capacity(events.len()), Map::new());
    for event in events {
        let Value::Object(mut event) = event else {
            return None;
        };
        let mut text = |name: &str| event.get_mut(name)?.as_str().map(str::to_owned);
        let (name, id) = (text("event")?, text("distinct_id")?);
        let (uuid, at) = (text("uuid")?.parse::<Uuid>().ok()?, text("timestamp")?);
        if results.contains_key(&uuid.to_string()) {
            continue;
        }
        let problem = match () {
            () if name.is_empty() => Some("missing_event_name"),
            () if name.len() > 200 => Some("event_name_too_long"),
            () if id.trim().is_empty() => Some("missing_distinct_id"),
            () if id.len() > 200 => Some("distinct_id_too_large"),
            () if parse_time(&at).is_none() => Some("invalid_event_timestamp"),
            () => None,
        };
        if let Some(problem) = problem {
            results.insert(
                uuid.to_string(),
                json!({"result": "drop", "details": problem}),
            );
            continue;
        }
        let mut properties = match event.remove("properties") {
            Some(Value::Object(properties)) => properties,
            _ => Map::new(),
        };
        // SDKs move these out of the properties. Later steps look for them there.
        for (from, to) in [("session_id", "$session_id"), ("window_id", "$window_id")] {
            if let Some(value @ Value::String(_)) = event.remove(from) {
                properties.insert(to.into(), value);
            }
        }
        let options = event.remove("options").unwrap_or_default();
        for (from, to) in [
            ("process_person_profile", "$process_person_profile"),
            ("cookieless_mode", "$cookieless_mode"),
            ("disable_skew_correction", "$ignore_sent_at"),
        ] {
            if let Some(value @ Value::Bool(_)) = options.get(from) {
                properties.insert(to.into(), value.clone());
            }
        }
        let ignore = properties.get("$ignore_sent_at") == Some(&true.into());
        records.push(Record::Event(Event {
            token: token.into(),
            uuid,
            event: name,
            distinct_id: id,
            timestamp: correct(parse_time(&at), (!ignore).then_some(sent), now),
            received_at: now,
            ip: ip.into(),
            properties,
        }));
        results.insert(uuid.to_string(), json!({"result": "ok"}));
    }
    Some((records, results))
}

pub async fn replay(
    State(app): State<Shared>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let record = match decode(&query, &headers, &body).and_then(replay_record) {
        Err(refused) => return refused.into_response(),
        Ok(record) => Record::Replay(record),
    };
    if store(&app, &[record]).await {
        Json(json!({"status": "Ok"})).into_response()
    } else {
        shed(&app)
    }
}

fn replay_record(root: Value) -> Result<Replay, Refused> {
    let events = match root {
        Value::Array(events) => events,
        one => vec![one],
    };
    let mut items = Vec::new();
    let mut first: Option<Replay> = None;
    for event in events {
        let Value::Object(mut event) = event else {
            return Err(bad("failed to parse request"));
        };
        let Some(Value::Object(mut properties)) = event.remove("properties") else {
            return Err(bad("replay event submitted without snapshot data"));
        };
        match properties.remove("$snapshot_data") {
            Some(Value::Array(more)) => items.extend(more),
            Some(one @ Value::Object(_)) => items.push(one),
            _ => return Err(bad("replay event submitted without snapshot data")),
        }
        if first.is_some() {
            continue;
        }
        let session = take_text(&mut properties, &["$session_id"])
            .ok_or_else(|| bad("replay event submitted without session id"))?;
        let valid = |c: char| c.is_ascii_alphanumeric() || c == '-';
        if session.len() > 70 || !session.chars().all(valid) {
            return Err(bad("replay event has invalid session id"));
        }
        let token = take_text(&mut event, &["token", "api_key"])
            .or_else(|| take_text(&mut properties, &["token"]));
        let uuid = take_text(&mut event, &["uuid"]).and_then(|text| text.parse().ok());
        first = Some(Replay {
            token: check_token(token)?,
            uuid: uuid.unwrap_or_else(Uuid::now_v7),
            distinct_id: take_text(&mut event, &["distinct_id"])
                .or_else(|| take_text(&mut properties, &["distinct_id"]))
                .unwrap_or_default(),
            window_id: take_text(&mut properties, &["$window_id"])
                .unwrap_or_else(|| session.clone()),
            session_id: session.to_lowercase(),
            received_at: Utc::now(),
            items: Value::Null,
        });
    }
    let mut record = first.ok_or_else(|| bad("request holds no event"))?;
    record.items = items.into();
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(query: &[(&str, &str)], kind: &str, body: &[u8]) -> Value {
        let query = query
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect();
        let mut headers = HeaderMap::new();
        headers.insert("content-type", kind.parse().unwrap());
        decode(&query, &headers, body).unwrap()
    }

    #[test]
    fn decodes_what_browsers_send() {
        use std::io::Write as _;
        let event = json!([{"event": "a+b", "properties": {"x": "é"}}]);
        let text = event.to_string();
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gzip.write_all(text.as_bytes()).unwrap();
        let gzip = gzip.finish().unwrap();
        let base64 = STANDARD.encode(&text);
        let form = format!("data={}", base64.replace('+', "%2B").replace('=', "%3D"));
        assert_eq!(read(&[], "text/plain", &gzip), event);
        assert_eq!(read(&[], "text/plain", text.as_bytes()), event);
        assert_eq!(
            read(
                &[("compression", "base64")],
                "application/x-www-form-urlencoded",
                form.as_bytes()
            ),
            event
        );
        assert_eq!(read(&[("data", &base64)], "text/plain", b""), event);
        assert_eq!(
            read(&[], "text/plain", STANDARD.encode(&gzip).as_bytes()),
            event
        );
    }

    #[test]
    fn corrects_the_clock() {
        let at = |text| parse_time(text).unwrap();
        let now = at("2026-01-01T12:00:00Z");
        let got = correct(
            Some(at("2026-01-01T11:00:00Z")),
            Some(at("2026-01-01T12:00:10Z")),
            now,
        );
        assert_eq!(got, at("2026-01-01T10:59:50Z"));
        assert_eq!(correct(Some(at("2026-01-03T00:00:00Z")), None, now), now);
    }
}
