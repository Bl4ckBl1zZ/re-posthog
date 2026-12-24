//! What all SDK endpoints have in common.

use std::borrow::Cow;
use std::net::{IpAddr, SocketAddr};

use app_core::client::behind_tunnel;
use app_core::config::Config;
use app_core::log::LogError;
use axum::extract::ConnectInfo;
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tower_http::cors::{AllowHeaders, AllowOrigin, CorsLayer};

use crate::body::BodyError;
use crate::intake::Refused;

/// Seconds that clients wait before they try again when we are overloaded. SDKs count
/// it up to 30, and give up after 3 more attempts.
pub const OVERLOADED: HeaderValue = HeaderValue::from_static("30");

/// Browsers send cookies with some requests, and then refuse `*`. They also hide
/// `Retry-After` unless it is exposed.
pub fn cors(methods: impl Into<tower_http::cors::AllowMethods>) -> CorsLayer {
    CorsLayer::new()
        .allow_methods(methods)
        .allow_headers(AllowHeaders::mirror_request())
        .allow_origin(AllowOrigin::mirror_request())
        .allow_credentials(true)
        .expose_headers([header::RETRY_AFTER])
        .vary([
            header::ORIGIN,
            header::ACCESS_CONTROL_REQUEST_METHOD,
            header::ACCESS_CONTROL_REQUEST_HEADERS,
        ])
}

pub const V0_METHODS: [Method; 3] = [Method::GET, Method::POST, Method::OPTIONS];
pub const V1_METHODS: [Method; 2] = [Method::POST, Method::OPTIONS];

/// Address of the client. The last entries of `X-Forwarded-For` come from our own
/// proxies, and only those can be trusted. Behind a tunnel see [`behind_tunnel`].
pub fn client_ip(config: &Config, request: &Parts) -> Option<IpAddr> {
    let header = config.client_ip_header.as_ref();
    let forwarded = forwarded_for(&request.headers, config.trusted_proxies);
    let forwarded = forwarded.map(|sender| behind_tunnel(header, &request.headers, sender));
    let ip = forwarded.or_else(|| {
        let connection = request.extensions.get::<ConnectInfo<SocketAddr>>();
        connection.map(|ConnectInfo(address)| address.ip())
    });
    ip.map(|ip| ip.to_canonical())
}

/// `None` if the header does not count or has no address there, such as `unknown`.
fn forwarded_for(headers: &HeaderMap, proxies: usize) -> Option<IpAddr> {
    if proxies == 0 {
        return None;
    }
    let lines = headers.get_all("x-forwarded-for").iter();
    let entries: Vec<&str> = lines
        .flat_map(|line| line.to_str().unwrap_or("?").split(','))
        .map(str::trim)
        .collect();
    // Fewer entries than proxies: the request did not come through all of them, and
    // the client can have written every entry.
    let entry = entries.get(entries.len().checked_sub(proxies)?)?;
    let with_port = || entry.parse::<SocketAddr>().ok().map(|a| a.ip());
    let bare = entry.trim_start_matches('[').trim_end_matches(']');
    bare.parse().ok().or_else(with_port)
}

/// Why a request with this header is refused. A mirror sends events on to a second
/// installation, and two that mirror each other would do that for ever. The status
/// makes the sender give up.
pub fn is_mirrored(headers: &HeaderMap) -> bool {
    headers.contains_key("x-mirrored-by")
}
pub const MIRRORED: &str = "this event was already sent on by a mirror, and is not taken again \
    (X-Mirrored-By)";

pub fn user_agent(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::USER_AGENT)?.to_str().ok()
}

/// An error of the older endpoints: plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reject {
    pub status: StatusCode,
    pub text: Cow<'static, str>,
}

impl Reject {
    pub fn bad(text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            text: text.into(),
        }
    }

    pub fn token(text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            text: text.into(),
        }
    }

    pub fn too_large(limit: impl std::fmt::Display) -> Self {
        Self {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            text: format!("maximum event size exceeded: {limit}").into(),
        }
    }

    pub fn decode(what: &str) -> Self {
        Self::bad(format!("failed to decode request: {what}"))
    }

    pub fn unavailable() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            text: "transient error, please retry".into(),
        }
    }
}

impl From<BodyError> for Reject {
    fn from(error: BodyError) -> Self {
        match error {
            BodyError::TooLarge(limit) => {
                Self::too_large(format_args!("payload is over {limit} bytes"))
            }
            // PostHog answers 408 to a client that stops sending, but browsers and
            // older SDKs throw the events away then.
            BodyError::Busy | BodyError::Stalled(_) => Self::unavailable(),
            BodyError::Closed => Self::decode("the body ended early"),
            BodyError::Corrupt => Self::decode("invalid GZIP data"),
        }
    }
}

impl From<Refused> for Reject {
    fn from(refused: Refused) -> Self {
        BodyError::from(refused).into()
    }
}

impl From<serde_json::Error> for Reject {
    fn from(error: serde_json::Error) -> Self {
        Self::bad(format!("failed to parse request: {error}"))
    }
}

impl From<LogError> for Reject {
    fn from(error: LogError) -> Self {
        match error {
            LogError::TooLarge { size, max } => {
                Self::too_large(format_args!("event has {size} bytes, over {max}"))
            }
            _ => Self::unavailable(),
        }
    }
}

impl IntoResponse for Reject {
    fn into_response(self) -> Response {
        let mut response = (self.status, self.text).into_response();
        if self.status == StatusCode::SERVICE_UNAVAILABLE {
            let headers = response.headers_mut();
            headers.insert(header::RETRY_AFTER, OVERLOADED);
        }
        response
    }
}

/// `Ok` without a body for old beacons.
pub fn ok(beacon: bool) -> Response {
    if beacon {
        return StatusCode::NO_CONTENT.into_response();
    }
    let json = HeaderValue::from_static("application/json");
    ([(header::CONTENT_TYPE, json)], r#"{"status":"Ok"}"#).into_response()
}

/// Why a token cannot be one of a project. Whether a project has it is not checked.
pub fn token_problem(token: &str) -> Option<&'static str> {
    const SECRET: [&str; 5] = ["phs_", "pha_", "phr_", "phh_", "phe_"];
    if token.is_empty() {
        Some("empty")
    } else if token.len() > 64 {
        Some("too_long")
    } else if !token.is_ascii() {
        Some("not_ascii")
    } else if token.starts_with("phx_") {
        Some("personal_api_key")
    } else if SECRET.iter().any(|prefix| token.starts_with(prefix)) {
        Some("secret_key")
    } else if token.contains('\0') {
        Some("null_byte")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwarded_addresses() {
        let of = |lines: &[&'static str], proxies| {
            let mut headers = HeaderMap::new();
            for line in lines {
                headers.append(
                    "x-forwarded-for",
                    HeaderValue::from_bytes(line.as_bytes()).unwrap(),
                );
            }
            forwarded_for(&headers, proxies).map(|ip| ip.to_string())
        };
        let ip = |ip: &str| Some(ip.to_owned());
        let chain = ["6.6.6.6, 203.0.113.7", "10.0.0.1"];
        assert_eq!(of(&chain, 0), None, "the header is not trusted");
        assert_eq!(of(&chain, 1), ip("10.0.0.1"));
        assert_eq!(
            of(&chain, 2),
            ip("203.0.113.7"),
            "not what the client claims"
        );
        assert_eq!(of(&["203.0.113.7"], 2), None, "one proxy was left out");
        assert_eq!(of(&["203.0.113.7:81"], 1), ip("203.0.113.7"));
        assert_eq!(of(&["[2001:db8::7]:81"], 1), ip("2001:db8::7"));
        assert_eq!(of(&["[2001:db8::7]"], 1), ip("2001:db8::7"));
        for bad in ["unknown", "", "_hidden:81", "1.2.3.4:99999", "\u{e9}"] {
            assert_eq!(of(&[bad], 1), None, "{bad}");
        }
        assert_eq!(of(&["203.0.113.7, unknown"], 1), None, "not another entry");
        assert_eq!(of(&[], 1), None);
    }

    #[tokio::test]
    async fn mapped_addresses_are_written_as_ipv4() {
        let mut context = app_core::testing::context();
        let ip = |context: &app_core::context::Context, chain: &str| {
            let peer: SocketAddr = "[::ffff:192.0.2.1]:80".parse().unwrap();
            let request = axum::http::Request::builder()
                .header("x-forwarded-for", chain)
                .extension(ConnectInfo(peer));
            let (parts, ()) = request.body(()).unwrap().into_parts();
            client_ip(&context.config, &parts).unwrap().to_string()
        };
        assert_eq!(ip(&context, "203.0.113.7"), "192.0.2.1");
        let mut config = (*context.config).clone();
        config.trusted_proxies = 1;
        context.config = std::sync::Arc::new(config);
        assert_eq!(ip(&context, "::ffff:203.0.113.7"), "203.0.113.7");
    }
}
