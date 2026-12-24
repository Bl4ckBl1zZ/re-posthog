//! Serves the embedded web app.

use axum::Extension;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

use crate::connections::Shared;
use crate::server::CONTENT_POLICY;

#[derive(RustEmbed)]
#[folder = "../../web/dist"]
struct Dist;

/// Changes whenever the embedded files change.
pub const VERSION: &str = env!("WEB_APP_HASH");

/// Rust-only builds work without the web app.
pub fn has_page() -> bool {
    Dist::get("index.html").is_some()
}

/// First path segments that belong to the API and the SDKs. An SDK must never
/// get a page: it would take the 200 for a stored event.
const RESERVED: [&str; 18] = [
    ".well-known",
    "_health",
    "api",
    "array",
    "assets",
    "batch",
    "capture",
    "decide",
    "e",
    "engage",
    "flags",
    "i",
    "s",
    "static",
    "site_app",
    "toolbar_oauth",
    "track",
    "uploaded_media",
];

/// Built files under `assets/` have a content hash in their name. Any other path
/// that a browser opens gets `index.html`, because the app routes in the browser.
pub async fn serve(method: Method, uri: Uri, headers: HeaderMap) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = uri.path().trim_start_matches('/');
    if let Some(name) = sdk_script(path) {
        return match Dist::get(&format!("static/{name}")) {
            Some(file) => {
                let headers = [
                    (
                        header::CONTENT_TYPE,
                        "application/javascript; charset=utf-8",
                    ),
                    (header::CACHE_CONTROL, "public, max-age=3600"),
                    // The SDK loads them with `crossorigin`, from every site.
                    (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
                ];
                (Extension(Shared), headers, file.data).into_response()
            }
            None => StatusCode::NOT_FOUND.into_response(),
        };
    }
    if let Some(file) = Dist::get(path) {
        let cache = if path.starts_with("assets/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        let mime = file.metadata.mimetype().to_owned();
        let headers = [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, cache.into()),
        ];
        return (Extension(Shared), headers, file.data).into_response();
    }
    let accept = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok());
    let is_page = is_page(path, accept.unwrap_or_default());
    match Dist::get("index.html").filter(|_| is_page) {
        Some(index) => {
            let headers = [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-cache"),
            ];
            let mut response = (headers, index.data).into_response();
            // Shared dashboards are made to be shown inside other pages.
            // The page that connects an app must not be shown under something else.
            let ancestors = match path.split('/').next() {
                Some("embedded") => Some("frame-ancestors *"),
                Some("oauth") => Some("frame-ancestors 'none'"),
                _ => None,
            };
            if let Some(ancestors) = ancestors {
                let policy = CONTENT_POLICY.replace("frame-ancestors 'self'", ancestors);
                if let Ok(policy) = HeaderValue::from_str(&policy) {
                    let name = header::CONTENT_SECURITY_POLICY;
                    response.headers_mut().insert(name, policy);
                }
            }
            response
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Every version of the SDK gets the scripts of the one version that is embedded, as
/// PostHog does it.
fn sdk_script(path: &str) -> Option<&str> {
    let mut parts = path.split('/');
    let first = parts.next()?;
    let (second, third) = (parts.next()?, parts.next());
    if parts.next().is_some() {
        return None;
    }
    match (first, third) {
        ("static", None) => Some(second),
        ("static", Some(name)) => Some(name),
        ("array", Some("array.js")) => Some("array.js"),
        _ => None,
    }
    .filter(|name| name.ends_with(".js"))
}

fn is_page(path: &str, accept: &str) -> bool {
    let first = path.split('/').next().unwrap_or_default();
    !RESERVED.contains(&first) && accept.contains("text/html")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_of_the_sdk() {
        assert_eq!(sdk_script("static/array.js"), Some("array.js"));
        assert_eq!(sdk_script("static/1.467.5/surveys.js"), Some("surveys.js"));
        assert_eq!(sdk_script("array/phc_x/array.js"), Some("array.js"));
        for other in [
            "array/phc_x/config.js",
            "static",
            "static/a/b/c.js",
            "assets/x.js",
        ] {
            assert_eq!(sdk_script(other), None, "{other}");
        }
    }

    #[test]
    fn only_browsers_get_pages_and_never_on_sdk_paths() {
        let browser = "text/html,application/xhtml+xml,*/*;q=0.8";
        for page in [
            "",
            "insights/new",
            "person/jo@example.com",
            "events",
            "surveys",
        ] {
            assert!(is_page(page, browser), "{page}");
            assert!(!is_page(page, "*/*"), "{page}");
        }
        for path in [
            "api",
            "api/nope",
            "assets/x",
            "e",
            "e/",
            "i/v0/e/",
            "batch/",
            "capture",
            "flags/",
            "decide",
            "s/",
            "array/phc_x/config",
            "static/x.js",
            "site_app/1/x/y/",
            "api/surveys",
        ] {
            assert!(!is_page(path, browser), "{path}");
        }
    }
}
