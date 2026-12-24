//! Lets people connect an app, such as an assistant that uses `/mcp`, by signing in: OAuth
//! 2.1 as the Model Context Protocol of 2026-07-28 wants it.
//!
//! - All clients are public. What protects a code is PKCE, and only with S256.
//! - A client is known by the address of a document with its metadata, or registers.
//! - A token acts as the user within what they allowed, like a personal API key, and is
//!   checked in the same places. It never has the scope `*`.
//! - Access tokens (`pha_`) last an hour. A refresh token (`phr_`) works once and is replaced;
//!   if it comes again, somebody else has it, and all tokens of the app end.
//! - Nothing is sent to a redirect address before the person has pressed a button on a page
//!   that shows it.

use app_core::error::ApiError;
use axum::extract::{FromRequest, Request};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Form, Json};
use http_body_util::Limited;
use reqwest::Url;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;

use super::Accounts;
use super::http::Service;
use app_core::context::Context;

pub mod clients;
pub mod consent;
pub mod tokens;

/// Of a grant in place of the id of a key.
pub const GRANT: &str = "oauth:";
pub const ACCESS_PREFIX: &str = "pha_";
const REFRESH_PREFIX: &str = "phr_";
/// Of a form at one of the endpoints.
const MAX_FORM: usize = 16 * 1024;
/// Every app gets these: who has connected it, and the names of their projects. Without them
/// it could not ask in which project to look.
const BASIC: [&str; 2] = ["project:read", "user:read"];

/// An error in the form that OAuth has for them.
#[derive(Debug)]
pub struct Refused {
    status: StatusCode,
    error: &'static str,
    detail: String,
}

impl Refused {
    fn new(error: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            error,
            detail: detail.into(),
        }
    }
}

impl From<ApiError> for Refused {
    fn from(error: ApiError) -> Self {
        let detail = error.to_string();
        let status = error.into_response().status();
        let error = match status {
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
                "temporarily_unavailable"
            }
            StatusCode::UNAUTHORIZED => "invalid_token",
            StatusCode::FORBIDDEN => "insufficient_scope",
            status if status.is_server_error() => "server_error",
            _ => "invalid_request",
        };
        Self {
            status,
            error,
            detail,
        }
    }
}

impl From<sqlx::Error> for Refused {
    fn from(error: sqlx::Error) -> Self {
        ApiError::from(error).into()
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        let body = json!({"error": self.error, "error_description": self.detail});
        (self.status, Json(body)).into_response()
    }
}

/// A small form, or the same as JSON, which some clients send.
async fn read<T: DeserializeOwned>(request: Request) -> Result<T, Refused> {
    let request = request.map(|body| axum::body::Body::new(Limited::new(body, MAX_FORM)));
    let kind = request.headers().get(header::CONTENT_TYPE);
    let is_json = kind.is_some_and(|kind| kind.as_bytes().starts_with(b"application/json"));
    let wrong = |detail: String| Refused::new("invalid_request", detail);
    match is_json {
        true => {
            let body = Json::<T>::from_request(request, &()).await;
            body.map(|body| body.0)
                .map_err(|error| wrong(error.body_text()))
        }
        false => {
            let body = Form::<T>::from_request(request, &()).await;
            body.map(|body| body.0)
                .map_err(|error| wrong(error.body_text()))
        }
    }
}

impl Accounts {
    /// Whether a token may be meant for this address. There is only one server here, so all
    /// tokens are for it.
    fn is_ours(&self, resource: &str) -> bool {
        let Ok(url) = resource.parse::<Url>() else {
            return false;
        };
        let is_place = matches!(url.path().trim_end_matches('/'), "" | "/mcp" | "/api");
        let is_plain = url.username().is_empty() && url.password().is_none();
        is_place && is_plain && self.site == url.origin().ascii_serialization()
    }
}

/// What apps may ask for: what the tools need.
fn scopes() -> Vec<&'static str> {
    app_ai::mcp::scopes(false)
}

/// Says nothing about anybody, so every page may read it.
fn open(body: Value) -> Response {
    let everyone = HeaderValue::from_static("*");
    let headers = [(header::ACCESS_CONTROL_ALLOW_ORIGIN, everyone)];
    (headers, Json(body)).into_response()
}

fn resource(site: &str, path: &str) -> Value {
    json!({
        "resource": format!("{site}{path}"),
        "authorization_servers": [site],
        "scopes_supported": scopes(),
        "bearer_methods_supported": ["header"],
        "resource_name": "Analytics",
    })
}

fn server(site: &str) -> Value {
    json!({
        "issuer": site,
        "authorization_endpoint": format!("{site}/oauth/authorize"),
        "token_endpoint": format!("{site}/oauth/token"),
        "registration_endpoint": format!("{site}/oauth/register"),
        "revocation_endpoint": format!("{site}/oauth/revoke"),
        "introspection_endpoint": format!("{site}/oauth/introspect"),
        "userinfo_endpoint": format!("{site}/oauth/userinfo"),
        "scopes_supported": scopes(),
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true,
    })
}

/// The endpoints that programs use. Their form is that of the standards and not of our API, so
/// they are not in its description.
pub fn routes(router: OpenApiRouter<Context>) -> OpenApiRouter<Context> {
    let of_site = |Service(accounts): Service| async move { open(resource(&accounts.site, "")) };
    let of_mcp = |Service(accounts): Service| async move { open(resource(&accounts.site, "/mcp")) };
    let of_server = |Service(accounts): Service| async move { open(server(&accounts.site)) };
    let mut router = router
        .route("/.well-known/oauth-protected-resource", get(of_site))
        .route("/.well-known/oauth-protected-resource/mcp", get(of_mcp))
        .route("/.well-known/oauth-authorization-server", get(of_server));
    for (path, route) in [
        ("/oauth/register", post(clients::register)),
        ("/oauth/token", post(tokens::token)),
        ("/oauth/revoke", post(tokens::revoke)),
        ("/oauth/introspect", post(tokens::introspect)),
        (
            "/oauth/userinfo",
            get(tokens::userinfo).post(tokens::userinfo),
        ),
    ] {
        router = router
            .route(path, route.clone())
            .route(&format!("{path}/"), route);
    }
    router
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_fits_the_addresses() {
        let site = "https://a.example";
        assert_eq!(server(site)["issuer"], site);
        assert_eq!(resource(site, "/mcp")["resource"], "https://a.example/mcp");
        let asked = scopes();
        assert!(
            asked
                .iter()
                .all(|scope| *scope != "*" && scope.contains(':'))
        );
        assert!(BASIC.iter().all(|scope| asked.contains(scope)), "{asked:?}");
        let known = crate::accounts::SCOPE_OBJECTS;
        let unknown = asked.iter().filter(|scope| {
            let object = scope.split(':').next().unwrap_or_default();
            !known.contains(&object)
        });
        assert_eq!(unknown.count(), 0, "a key could not have one of {asked:?}");
    }
}
