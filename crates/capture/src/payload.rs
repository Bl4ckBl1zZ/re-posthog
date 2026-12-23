//! Finds the JSON in a request to one of the older endpoints. SDKs have wrapped it in
//! base64, forms, gzip and lz-string, often without saying so.

use axum::http::{HeaderMap, StatusCode, header};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, Utc};

use crate::body::{self, BodyError, Buffer, Encoding, Unpacked};
use crate::http::Reject;
use crate::intake::INLINE_BYTES;
use crate::lz64;
use crate::timestamp;

/// How much of the text decides what it looks like.
const LOOK: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    Gzip,
    Lz64,
    Base64,
}

impl Compression {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "gzip" | "gzip-js" => Self::Gzip,
            "lz64" | "lz-string" => Self::Lz64,
            "base64" | "b64" => Self::Base64,
            _ => return None,
        })
    }
}

#[derive(Default)]
pub struct Query {
    pub compression: Option<Compression>,
    pub data: Option<String>,
    pub sent_at: Option<DateTime<Utc>>,
    pub beacon: bool,
}

impl Query {
    /// Values that make no sense are ignored.
    pub fn parse(query: Option<&str>) -> Self {
        let mut parsed = Self::default();
        for (key, value) in form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
            match &*key {
                "compression" => {
                    parsed.compression = Compression::from_name(&value.to_lowercase());
                }
                "data" => parsed.data = Some(value.into_owned()).filter(|data| !data.is_empty()),
                "_" | "sent_at" => {
                    let millis = value.parse().ok();
                    parsed.sent_at = millis.and_then(timestamp::sent_at_from_millis);
                }
                "beacon" => parsed.beacon = value == "1",
                _ => {}
            }
        }
        parsed
    }
}

pub fn is_form(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .is_some_and(|value| value == "application/x-www-form-urlencoded")
}

/// A body that may still have something around the JSON.
pub struct Payload {
    buffer: Buffer,
    state: State,
    /// Its size without gzip or anything else, probably. `None` if it is small and
    /// ready, so that it needs no turn.
    pub size: Option<usize>,
}

enum State {
    AsSent,
    /// It was gzip, and is decompressed.
    Gunzipped,
    Json,
}

impl Payload {
    /// Decodes small bodies. `twice` is explained at [`decode`].
    pub fn new(
        body: Buffer,
        headers: &HeaderMap,
        query: &Query,
        twice: bool,
    ) -> Result<Self, Reject> {
        let bytes = body.as_slice();
        let is_plain = query.data.is_none() && !is_form(headers);
        let encoding = if is_plain && bytes.starts_with(&[0x1f, 0x8b]) {
            Encoding::Gzip
        } else if is_plain && matches!(bytes.first(), Some(b'{' | b'[')) {
            Encoding::Identity
        } else {
            let data = query.data.as_ref().map_or(0, String::len);
            let sent = bytes.len().max(data);
            let mut payload = Self {
                size: Some(sent * 10),
                state: State::AsSent,
                buffer: body,
            };
            if sent <= INLINE_BYTES {
                let mut copy = payload.buffer.another(INLINE_BYTES);
                copy.push(payload.buffer.as_slice())?;
                let copy = Self {
                    buffer: copy,
                    state: State::AsSent,
                    size: None,
                };
                match decode(copy, headers, query, INLINE_BYTES, twice) {
                    Ok(json) => {
                        payload.buffer = json;
                        payload.state = State::Json;
                        payload.size = None;
                    }
                    Err(reject) if reject.status == StatusCode::PAYLOAD_TOO_LARGE => {
                        payload.size = Some(INLINE_BYTES * 4);
                    }
                    Err(reject) => return Err(reject),
                }
            }
            return Ok(payload);
        };
        Ok(match body::unpack(encoding, body)? {
            Unpacked::Now(buffer) => Self {
                buffer,
                state: if encoding == Encoding::Gzip {
                    State::Gunzipped
                } else {
                    State::AsSent
                },
                size: None,
            },
            Unpacked::Later { body, size } => Self {
                buffer: body,
                state: State::AsSent,
                size: Some(size),
            },
        })
    }
}

fn looks_like_base64(bytes: &[u8]) -> bool {
    let is_base64 = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
    !bytes.is_empty() && bytes.len().is_multiple_of(4) && bytes.iter().take(LOOK).all(is_base64)
}

fn looks_like_form(bytes: &[u8]) -> bool {
    let start = &bytes[..bytes.len().min(LOOK)];
    let mut fields = start.split(|&b| b == b'&');
    let names: [&[u8]; 4] = [b"data=", b"_=", b"ip=", b"compression="];
    fields.any(|field| names.iter().any(|name| field.starts_with(name)))
}

/// `None` if it is not base64 after all.
fn decode_base64(bytes: &[u8], mut output: Buffer) -> Result<Option<Buffer>, BodyError> {
    output.reserve(bytes.len() / 4 * 3)?;
    let decoded = STANDARD.decode_vec(bytes, output.vec());
    Ok(decoded.is_ok().then_some(output))
}

/// Decodes everything around the JSON. `unwrap_twice` is for the oldest paths, which
/// accept base64 inside of the rest.
pub fn decode(
    payload: Payload,
    headers: &HeaderMap,
    query: &Query,
    limit: usize,
    unwrap_twice: bool,
) -> Result<Buffer, Reject> {
    let text = match payload.state {
        State::Json => return Ok(payload.buffer),
        State::Gunzipped => {
            if std::str::from_utf8(payload.buffer.as_slice()).is_err() {
                return Err(Reject::decode("invalid gzip data"));
            }
            payload.buffer
        }
        State::AsSent => unwrap(payload.buffer, headers, query, limit)?,
    };
    if unwrap_twice && looks_like_base64(text.as_slice()) {
        let inner = decode_base64(text.as_slice(), text.another(limit))?;
        if let Some(inner) = inner.filter(|i| std::str::from_utf8(i.as_slice()).is_ok()) {
            return Ok(inner);
        }
    }
    Ok(text)
}

fn unwrap(
    body: Buffer,
    headers: &HeaderMap,
    query: &Query,
    limit: usize,
) -> Result<Buffer, Reject> {
    let mut payload = body;
    if let Some(data) = &query.data {
        let mut buffer = payload.another(limit);
        buffer.push(data.as_bytes())?;
        payload = buffer;
    }
    if payload.as_slice().is_empty() {
        return Err(Reject::bad("request missing data payload"));
    }
    if !looks_like_form(payload.as_slice())
        && looks_like_base64(payload.as_slice())
        && let Some(decoded) = decode_base64(payload.as_slice(), payload.another(limit))?
    {
        payload = decoded;
    }

    let mut form_compression = None;
    if is_form(headers) {
        if !looks_like_form(payload.as_slice()) {
            let what = "expected form data in POST request payload";
            return Err(Reject::decode(what));
        }
        let mut data = None;
        for (key, value) in form_urlencoded::parse(payload.as_slice()) {
            match &*key {
                "compression" => {
                    form_compression = Compression::from_name(&value.to_lowercase());
                }
                "data" => {
                    let mut buffer = payload.another(limit);
                    buffer.push(value.as_bytes())?;
                    data = Some(buffer);
                }
                _ => {}
            }
        }
        if let Some(mut data) = data {
            // A `+` in base64 that was not escaped has become a space.
            let start = &data.as_slice()[..data.as_slice().len().min(LOOK)];
            let is_base64 = |b: &u8| *b == b' ' || looks_like_base64(&[*b; 4]);
            if data.as_slice().len().is_multiple_of(4) && start.iter().all(is_base64) {
                for byte in data.vec().iter_mut().filter(|byte| **byte == b' ') {
                    *byte = b'+';
                }
            }
            payload = data;
        }
    }

    let from_header = || {
        let value = headers.get(header::CONTENT_ENCODING)?;
        Compression::from_name(value.to_str().ok()?)
    };
    let compression = query.compression.or(form_compression).or_else(from_header);
    if is_form(headers)
        && compression == Some(Compression::Base64)
        && looks_like_base64(payload.as_slice())
        && let Some(decoded) = decode_base64(payload.as_slice(), payload.another(limit))?
    {
        payload = decoded;
    }

    let bytes = payload.as_slice();
    if compression == Some(Compression::Gzip) || bytes.starts_with(&[0x1f, 0x8b]) {
        let text = body::decompress(Encoding::Gzip, &payload, limit)?;
        if std::str::from_utf8(text.as_slice()).is_err() {
            return Err(Reject::decode("invalid gzip data"));
        }
        return Ok(text);
    }
    if compression == Some(Compression::Lz64) {
        // What PostHog does with bytes that are not text. It ends in a parse error.
        let bytes = match std::str::from_utf8(bytes) {
            Ok(_) => bytes,
            Err(_) => b"INVALID_UTF8",
        };
        return lz64::decompress(bytes, payload.another(limit), limit).map_err(|e| match e {
            BodyError::Corrupt => Reject::decode("decompress_lz64: failed decompress to UTF16"),
            other => other.into(),
        });
    }
    if std::str::from_utf8(bytes).is_err() {
        return Err(Reject::decode("invalid UTF8 in request payload"));
    }
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use proptest::prelude::*;

    use super::*;
    use crate::intake::Budget;

    const LIMIT: usize = 20_000;

    fn run(body: &[u8], query: &str, form: bool, twice: bool) -> Result<Vec<u8>, Reject> {
        let budget = Arc::new(Budget::new(1 << 20));
        let hold = || budget.hold(0).unwrap();
        let mut buffer = Buffer::new(hold(), LIMIT);
        buffer.push(body).unwrap();
        let mut headers = HeaderMap::new();
        if form {
            let form = "application/x-www-form-urlencoded".parse().unwrap();
            headers.insert(header::CONTENT_TYPE, form);
        }
        let query = Query::parse(Some(query));
        let result = Payload::new(buffer, &headers, &query, twice)
            .and_then(|payload| decode(payload, &headers, &query, LIMIT, twice));
        let result = result.map(|text| {
            assert!(text.as_slice().len() <= LIMIT);
            text.as_slice().to_vec()
        });
        assert_eq!(budget.used(), 0, "everything is given back");
        result
    }

    proptest! {
        /// Whatever is around it, what comes out is text or an error.
        #[test]
        fn any_body(
            text in any::<bool>(),
            bytes in prop::collection::vec(any::<u8>(), 0..3000),
            layers in prop::collection::vec(0..4_u8, 0..4),
            compression in prop::sample::select(vec!["", "gzip", "lz64", "base64", "?"]),
            form: bool,
            twice: bool,
        ) {
            use std::io::Write as _;
            let mut body = bytes;
            if text {
                body = String::from_utf8_lossy(&body).into_owned().into_bytes();
            }
            for layer in layers {
                body = match layer {
                    0 => STANDARD.encode(&body).into_bytes(),
                    1 => {
                        let level = flate2::Compression::fast();
                        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), level);
                        gzip.write_all(&body).unwrap();
                        gzip.finish().unwrap()
                    }
                    2 => {
                        let text = String::from_utf8_lossy(&body);
                        let units: Vec<u16> = text.encode_utf16().collect();
                        lz_str::compress_to_base64(&units).into_bytes()
                    }
                    _ => {
                        let text = form_urlencoded::byte_serialize(&body).collect::<String>();
                        format!("compression={compression}&data={text}").into_bytes()
                    }
                };
            }
            body.truncate(LIMIT);
            if let Ok(output) = run(&body, &format!("compression={compression}"), form, twice) {
                prop_assert!(std::str::from_utf8(&output).is_ok());
            }
        }
    }

    #[test]
    fn queries() {
        let query = Query::parse(Some(
            "compression=GZIP-js&_=1751371210000&beacon=1&data=a%2Bb+c",
        ));
        assert_eq!(query.compression, Some(Compression::Gzip));
        assert_eq!(query.sent_at.unwrap().timestamp(), 1_751_371_210);
        assert_eq!((query.beacon, query.data.as_deref()), (true, Some("a+b c")));
        let query = Query::parse(Some("compression=x&_=yesterday&beacon=true&data="));
        assert!(query.compression.is_none() && query.sent_at.is_none());
        assert!(!query.beacon && query.data.is_none());
        assert!(
            Query::parse(Some("_=1751371210")).sent_at.is_none(),
            "seconds"
        );
    }
}
