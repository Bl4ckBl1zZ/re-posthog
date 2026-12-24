//! Parts that the handlers share: input, cookies, origin check, lists.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use app_capture::{Arriving, Counted};
use app_core::client::{ClientAddress, behind_tunnel};
use app_core::error::{ApiError, ErrorBody};
use app_core::http::{Held, check_room};
use axum::Json;
use axum::body::HttpBody;
use axum::extract::{
    ConnectInfo, FromRequest, FromRequestParts, Path, Query, Request, rejection::BytesRejection,
};
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode, header, request::Parts};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use http_body_util::Limited;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::Accounts;

/// The accounts service, which `main` adds to the router as an extension.
pub struct Service(pub Arc<Accounts>);

impl<S: Sync> FromRequestParts<S> for Service {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, ApiError> {
        let accounts = parts.extensions.get::<Arc<Accounts>>().cloned();
        let missing = || ApiError::Unavailable("Accounts are not set up on this server.".into());
        accounts.map(Self).ok_or_else(missing)
    }
}

/// Address of the client. If it is not known, all such clients count as one: a
/// limit that is too strict is better than none.
pub struct Client(pub IpAddr);

impl<S: Sync> FromRequestParts<S> for Client {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let Service(accounts) = Service::from_request_parts(parts, state).await?;
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>();
        let peer = peer.map(|peer| peer.0.ip());
        Ok(Self(accounts.address_of(&parts.headers, peer)))
    }
}

tokio::task_local! {
    static PEER: Option<IpAddr>;
}

/// Makes the address of the client known to `Authorizer`, which only gets headers.
/// Other modules find it in the request.
pub async fn remember_peer(mut request: Request, next: Next) -> Response {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>();
    let peer = peer.map(|peer| peer.0.ip());
    if let Some(accounts) = request.extensions().get::<Arc<Accounts>>().cloned() {
        let address = accounts.address_of(request.headers(), peer);
        request.extensions_mut().insert(ClientAddress(address));
    }
    PEER.scope(peer, next.run(request)).await
}

/// What pages load as a picture, a style, a frame and so on is never read as the person who is
/// signed in, except for pictures of people. A recorded page can name any address, and is shown
/// on this site, where the browser would send the session along. Our own pages ask with
/// `fetch`, and a person opens a download as a document.
pub async fn no_session_for_parts(mut request: Request, next: Next) -> Response {
    let kind = request.headers().get("sec-fetch-dest");
    let is_part = kind.is_some_and(|kind| !matches!(kind.as_bytes(), b"empty" | b"document"));
    let path = request.uri().path();
    if is_part && path.starts_with("/api/") && !path.trim_end_matches('/').ends_with("/picture") {
        request.headers_mut().remove(header::COOKIE);
    }
    next.run(request).await
}

/// The largest body from someone who is not signed in and has no key.
const STRANGER: usize = 64 * 1024;
/// The largest body of forms that people fill in before they are signed in.
const FORM: usize = 16 * 1024;
/// How many seconds a client should wait when the server is busy.
const WAIT: HeaderValue = HeaderValue::from_static("5");
/// Between two parts of a body.
const PAUSE: Duration = Duration::from_secs(60);
/// First parts of the paths for events, logs and the like, which limit bodies themselves.
const INTAKE: [&str; 8] = ["batch", "capture", "e", "engage", "i", "s", "track", "v1"];

/// How much of a body the sender of a request may send, for those who read it before a
/// handler does.
pub(crate) async fn body_limit(extensions: &Extensions, headers: &HeaderMap, most: usize) -> usize {
    match extensions.get::<Arc<Accounts>>().cloned() {
        Some(accounts) if accounts.check_known(headers).await.is_err() => STRANGER,
        _ => most,
    }
}

/// Handlers read the body before they ask who sent it, and a list of numbers takes 30 times
/// the memory of its text. So the sender of a large one has to be known first, and what others
/// send has a room of its own once it is read: see [`Held`]. All bodies count against one budget
/// while they arrive, see `app_capture::arriving`.
pub async fn check_large(mut request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let is_ours = path.starts_with("/api/") || path.trim_end_matches('/') == "/mcp";
    // Postgres refuses NUL in text, and not every handler looks for it.
    if is_ours && path.contains("%00") {
        return ApiError::NotFound.into_response();
    }
    // Its address is the permission, and it is not kept in memory.
    let is_file = path == "/api/error_tracking/symbol_set_file";
    let size = HttpBody::size_hint(request.body()).upper();
    let is_large = size.is_none_or(|size| size > STRANGER as u64);
    let mut is_known = false;
    if is_ours && !is_file && !HttpBody::is_end_stream(request.body()) {
        let accounts = request.extensions().get::<Arc<Accounts>>().cloned();
        let known = match accounts {
            Some(accounts) => accounts.check_known(request.headers()).await,
            None => Ok(()),
        };
        is_known = known.is_ok();
        if let Err(error) = known
            && is_large
        {
            if size.is_some() {
                return hang_up(error.into_response());
            }
            // It may still be a small one: some proxies do not say.
            let limited = |body| axum::body::Body::new(Limited::new(body, STRANGER));
            request = request.map(limited);
        }
    }
    if HttpBody::is_end_stream(request.body()) {
        return next.run(request).await;
    }
    let first = request.uri().path().split('/').nth(1).unwrap_or_default();
    let counted = if is_file {
        Counted::Never(PAUSE)
    } else if INTAKE.contains(&first) {
        Counted::Elsewhere
    } else {
        Counted::Here(PAUSE)
    };
    let address = request.extensions().get::<ClientAddress>();
    let address = address.map(|address| address.network());
    let held = Held::new(is_known);
    let (mut parts, body) = request.into_parts();
    parts.extensions.insert(held.clone());
    let (body, outcome) = Arriving::body(body, address, counted);
    let mut response = next.run(Request::from_parts(parts, body)).await;
    drop(held);
    if response.status() == StatusCode::SERVICE_UNAVAILABLE {
        let wait = response.headers_mut().entry(header::RETRY_AFTER);
        wait.or_insert(WAIT);
    }
    if outcome.is_read() {
        return response;
    }
    if !outcome.is_refused() || matches!(counted, Counted::Elsewhere) {
        return hang_up(response);
    }
    let detail = "The server is busy, or the request came too slowly. Try again.";
    let mut response = ApiError::Unavailable(detail.into()).into_response();
    response.headers_mut().insert(header::RETRY_AFTER, WAIT);
    hang_up(response)
}

/// The connection ends after an answer to a body that was not read. Without this header, a
/// proxy sends the next request on it, maybe of somebody else, and that one fails.
fn hang_up(mut response: Response) -> Response {
    let close = HeaderValue::from_static("close");
    response.headers_mut().insert(header::CONNECTION, close);
    response
}

/// Each trusted proxy adds one address at the end. What is in front of those
/// comes from the client and can be made up.
fn forwarded_for(headers: &HeaderMap, proxies: usize) -> Option<IpAddr> {
    let values = headers.get_all("x-forwarded-for").iter();
    // The client's part may have any bytes. That must not hide what the proxies added.
    let text: Vec<_> = values
        .map(|value| String::from_utf8_lossy(value.as_bytes()))
        .collect();
    let text = text.join(",");
    let address = text.rsplit(',').nth(proxies.checked_sub(1)?)?.trim();
    // Some proxies add the port, and brackets around IPv6.
    let with_port = || address.parse().map(|address: SocketAddr| address.ip());
    let bare = address.trim_start_matches('[').trim_end_matches(']');
    bare.parse().or_else(|_| with_port()).ok()
}

/// A JSON body. Other content types are refused, since a page of another site
/// can send those without asking.
pub struct Body<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Body<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let held = request.extensions().get::<Held>().cloned();
        let check = |bytes: &[u8]| check_room(held.as_ref(), bytes);
        json_of(request, state, check).await.map(Self)
    }
}

/// Like `Body`, for forms that anybody can send. Only for types without values of any form: then
/// it takes about what its text does, and needs no place among the others.
pub struct Form<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Form<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let request = request.map(|body| axum::body::Body::new(Limited::new(body, FORM)));
        json_of(request, state, |_| Ok(())).await.map(Self)
    }
}

/// `check` sees the text before it is read.
async fn json_of<T: DeserializeOwned, S: Send + Sync>(
    request: Request,
    state: &S,
    check: impl FnOnce(&[u8]) -> Result<(), ApiError>,
) -> Result<T, ApiError> {
    let invalid = |code, detail: String, attr| ApiError::Invalid { code, detail, attr };
    let kind = request.headers().get(header::CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim();
    if !kind.eq_ignore_ascii_case("application/json") {
        let detail = "Send the body as application/json.";
        return Err(invalid("unsupported_media_type", detail.into(), None));
    }
    let bytes = axum::body::Bytes::from_request(request, state).await;
    let bytes =
        bytes.map_err(|error: BytesRejection| invalid("parse_error", error.body_text(), None))?;
    check(&bytes)?;
    serde_json::from_slice(&bytes).map_err(|error| {
        let detail = error.to_string();
        let missing = detail.strip_prefix("missing field `");
        match missing.and_then(|rest| rest.split_once('`')) {
            Some((field, _)) => invalid(
                "required",
                "This field is required.".into(),
                Some(field.to_owned()),
            ),
            None if error.is_data() => invalid("invalid_input", detail, None),
            None => invalid("parse_error", "The body is not valid JSON.".into(), None),
        }
    })
}

/// Like `Body`, but the request may have none.
pub struct OptionalBody<T>(pub T);

impl<T: DeserializeOwned + Default, S: Send + Sync> FromRequest<S> for OptionalBody<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        if HttpBody::is_end_stream(request.body()) {
            return Ok(Self(T::default()));
        }
        Body::from_request(request, state)
            .await
            .map(|Body(body)| Self(body))
    }
}

/// Ids in the path. One that cannot exist is not found.
pub struct Ids<T>(pub T);

impl<T: DeserializeOwned + Send, S: Send + Sync> FromRequestParts<S> for Ids<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        // Postgres refuses NUL in text.
        if parts.uri.path().contains("%00") {
            return Err(ApiError::NotFound);
        }
        let ids = Path::<T>::from_request_parts(parts, state).await;
        ids.map(|Path(ids)| Self(ids))
            .map_err(|_| ApiError::NotFound)
    }
}

pub struct Params<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequestParts<S> for Params<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        if parts.uri.query().is_some_and(|query| query.contains("%00")) {
            let detail = "NUL is not allowed.".into();
            return Err(ApiError::Invalid {
                code: "invalid_input",
                detail,
                attr: None,
            });
        }
        let query = Query::<T>::from_request_parts(parts, state).await;
        query.map(|Query(query)| Self(query)).map_err(|error| {
            let detail = error.body_text();
            ApiError::Invalid {
                code: "invalid_input",
                detail,
                attr: None,
            }
        })
    }
}

/// For fields where `null` is a value: `None` if absent, `Some(None)` for null.
pub fn nullable<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
}

#[derive(Serialize, ToSchema)]
pub struct Success {
    pub success: bool,
}

pub const SUCCESS: Json<Success> = Json(Success { success: true });

/// An error with a status and code that the shared type does not have.
pub fn error(status: StatusCode, code: &str, detail: &str) -> Response {
    let body = ErrorBody {
        r#type: "authentication_error".into(),
        code: code.into(),
        detail: detail.into(),
        attr: None,
    };
    (status, Json(body)).into_response()
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Paging {
    /// Default 100, at most 500.
    limit: Option<usize>,
    offset: Option<usize>,
}

/// A list in PostHog's format.
#[derive(Serialize, ToSchema)]
pub struct Page<T> {
    /// In the whole list.
    pub count: usize,
    pub next: Option<String>,
    pub previous: Option<String>,
    pub results: Vec<T>,
}

impl<T> Page<T> {
    /// `url` is the address of the list without a query.
    pub fn new(all: Vec<T>, paging: &Paging, url: &str) -> Json<Self> {
        let count = all.len();
        let limit = paging.limit.unwrap_or(100).clamp(1, 500);
        let offset = paging.offset.unwrap_or(0).min(count);
        let link = |offset: usize| format!("{url}?limit={limit}&offset={offset}");
        Json(Self {
            count,
            next: (offset + limit < count).then(|| link(offset + limit)),
            previous: (offset > 0).then(|| link(offset.saturating_sub(limit))),
            results: all.into_iter().skip(offset).take(limit).collect(),
        })
    }
}

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

/// The key of `Authorization: Bearer`. Other schemes are not ours: a proxy in
/// front may use Basic for itself.
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let (scheme, key) = text(headers, "authorization")?.trim().split_once(' ')?;
    let key = key.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !key.is_empty()).then_some(key)
}

impl Accounts {
    /// Without `peer` the one from `remember_peer` counts.
    pub fn address_of(&self, headers: &HeaderMap, peer: Option<IpAddr>) -> IpAddr {
        let known = || peer.or_else(|| PEER.try_with(|peer| *peer).ok().flatten());
        let header = self.client_ip_header.as_ref();
        let forwarded = forwarded_for(headers, self.trusted_proxies);
        let forwarded = forwarded.map(|sender| behind_tunnel(header, headers, sender));
        let address = forwarded.or_else(known);
        if address.is_none() {
            tracing::warn!("the address of a client is not known; limits count for all together");
        }
        let address = address.unwrap_or(Ipv4Addr::UNSPECIFIED.into());
        address.to_canonical()
    }

    fn is_https(&self) -> bool {
        self.site.starts_with("https://")
    }

    /// Browsers send `Origin` with every request that changes something, and a
    /// page cannot forge it.
    pub fn check_origin(&self, headers: &HeaderMap) -> Result<(), ApiError> {
        match text(headers, "origin") {
            Some(origin) if origin.eq_ignore_ascii_case(&self.site) => Ok(()),
            _ => Err(ApiError::Forbidden),
        }
    }

    /// For requests without a session: tools send no `Origin`, but the page of
    /// another site must not sign its visitors in here.
    pub fn check_foreign_origin(&self, headers: &HeaderMap) -> Result<(), ApiError> {
        if headers.contains_key(header::ORIGIN) {
            self.check_origin(headers)?;
        }
        Ok(())
    }

    /// `__Host-` makes browsers refuse a cookie set by another subdomain.
    fn cookie_name(&self) -> &'static str {
        if self.is_https() {
            "__Host-session"
        } else {
            "session"
        }
    }

    pub fn session_token<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        let name = self.cookie_name();
        let cookies = headers.get_all(header::COOKIE).iter();
        cookies
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .filter_map(|cookie| cookie.trim().split_once('='))
            .find_map(|(key, value)| (key == name && !value.is_empty()).then_some(value))
    }

    /// Without a token the browser deletes the cookie.
    pub fn session_cookie(&self, token: Option<&str>) -> HeaderValue {
        let name = self.cookie_name();
        let secure = if self.is_https() { "; Secure" } else { "" };
        let age = token.map_or(0, |_| super::login::SESSION_DAYS * 86_400);
        let token = token.unwrap_or_default();
        let cookie =
            format!("{name}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{secure}");
        cookie.parse().expect("tokens are letters and digits")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_from_trusted_proxies_count() {
        let mut headers = HeaderMap::new();
        headers.append("x-forwarded-for", "1.1.1.1, 2.2.2.2".parse().unwrap());
        headers.append("x-forwarded-for", "3.3.3.3".parse().unwrap());
        let address = |hops| forwarded_for(&headers, hops).map(|a| a.to_string());
        assert_eq!(address(1).unwrap(), "3.3.3.3");
        assert_eq!(address(2).unwrap(), "2.2.2.2");
        assert_eq!(address(4), None);
        assert_eq!(address(0), None);
        let strange = HeaderValue::from_bytes(b"\xe9\xff, 192.0.2.1").unwrap();
        let headers =
            HeaderMap::from_iter([(header::HeaderName::from_static("x-forwarded-for"), strange)]);
        let address = forwarded_for(&headers, 1).unwrap();
        assert_eq!(address.to_string(), "192.0.2.1");
        for (text, expected) in [
            ("192.0.2.1:443", Some("192.0.2.1")),
            ("[2001:db8::1]:443", Some("2001:db8::1")),
            ("[2001:db8::1]", Some("2001:db8::1")),
            ("2001:db8::1", Some("2001:db8::1")),
            ("unknown", None),
            ("", None),
        ] {
            let headers = HeaderMap::from_iter([(
                header::HeaderName::from_static("x-forwarded-for"),
                text.parse().unwrap(),
            )]);
            let address = forwarded_for(&headers, 1).map(|a| a.to_string());
            assert_eq!(address.as_deref(), expected, "{text}");
        }
    }

    #[test]
    fn only_bearer_keys_are_read() {
        let key = |value: &str| {
            let headers = HeaderMap::from_iter([(header::AUTHORIZATION, value.parse().unwrap())]);
            bearer(&headers).map(str::to_owned)
        };
        assert_eq!(key("Bearer phx_a").unwrap(), "phx_a");
        assert_eq!(key("bearer  phx_a ").unwrap(), "phx_a");
        for other in ["Basic abc", "Bearer", "Bearer ", "phx_a"] {
            assert_eq!(key(other), None);
        }
    }

    #[test]
    fn pages_link_to_their_neighbours() {
        let paging = |limit, offset| Paging { limit, offset };
        let Json(page) = Page::new(vec![1, 2, 3, 4, 5], &paging(Some(2), Some(2)), "/x/");
        assert_eq!((page.count, page.results), (5, vec![3, 4]));
        assert_eq!(page.next.unwrap(), "/x/?limit=2&offset=4");
        assert_eq!(page.previous.unwrap(), "/x/?limit=2&offset=0");
        let Json(page) = Page::new(vec![1], &paging(Some(usize::MAX), Some(usize::MAX)), "/x/");
        assert!(page.results.is_empty() && page.next.is_none());
    }
}
