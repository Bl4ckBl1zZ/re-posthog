//! The public page of a survey: `/external_surveys/<id>`, as in PostHog.
//!
//! Its content comes from the people who write surveys, and the address is that of the app.
//! So the page is sandboxed: scripts in it have no origin, and with it no session.

use app_core::context::Context;
use app_core::error::ApiError;
use app_flags::surveys::{Page, page};
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderName, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::json;
use uuid::Uuid;

const HTML: &str = include_str!("hosted.html");

pub fn routes() -> Router<Context> {
    let file = |kind: &'static str, text: &'static str| {
        get(move || async move {
            let headers = [
                (header::CONTENT_TYPE, kind),
                (header::CACHE_CONTROL, "public, max-age=300"),
            ];
            (headers, text)
        })
    };
    Router::new()
        .route(
            "/external_surveys/page.css",
            file("text/css; charset=utf-8", include_str!("hosted.css")),
        )
        .route(
            "/external_surveys/page.js",
            file(
                "application/javascript; charset=utf-8",
                include_str!("hosted.js"),
            ),
        )
        .route("/external_surveys/{id}", get(show))
        .route("/external_surveys/{id}/", get(show))
}

async fn show(State(context): State<Context>, Path(id): Path<String>) -> Response {
    let found = match id.parse::<Uuid>() {
        Ok(id) => page(&context, id).await,
        Err(_) => Ok(None),
    };
    match found {
        Ok(Some(page)) if page.is_open => survey(&page),
        // The same for one that never was, so that nobody can find out which exist.
        Ok(_) | Err(ApiError::NotFound) => {
            let text =
                "<h1>This survey is not open</h1><p>It has ended, or has not started yet.</p>";
            answer(StatusCode::NOT_FOUND, "Survey", "en", text, "", false)
        }
        Err(_) => {
            let text = "<h1>Try again in a moment</h1><p>The survey cannot be shown right now.</p>";
            let status = StatusCode::SERVICE_UNAVAILABLE;
            answer(status, "Survey", "en", text, "", false)
        }
    }
}

fn survey(page: &Page) -> Response {
    // Nothing in it can end the element.
    let data = json!({"survey": page.survey, "token": page.token}).to_string();
    let data = data.replace('<', "\\u003c");
    let scripts = format!(
        "<script id=\"data\" type=\"application/json\">{data}</script>\n\
         <script src=\"/static/array.js\"></script>\n\
         <script src=\"/external_surveys/page.js\"></script>"
    );
    let title = page.survey["name"].as_str().unwrap_or("Survey");
    let text = "<p role=\"status\">Loading…</p>";
    answer(
        StatusCode::OK,
        title,
        &page.language,
        text,
        &scripts,
        page.can_embed,
    )
}

/// `title` and `language` are texts, the others HTML.
fn answer(
    status: StatusCode,
    title: &str,
    language: &str,
    text: &str,
    scripts: &str,
    can_embed: bool,
) -> Response {
    let mut html = String::with_capacity(HTML.len() + scripts.len() + 200);
    let mut rest = HTML;
    // One pass, so that a name with `{scripts}` in it is only a name.
    while let Some((before, after)) = rest.split_once('{') {
        html.push_str(before);
        let (name, after) = after.split_once('}').unwrap_or((after, ""));
        match name {
            "title" => html.push_str(&escape(title)),
            "language" => html.push_str(&escape(language)),
            "text" => html.push_str(text),
            _ => html.push_str(scripts),
        }
        rest = after;
    }
    html.push_str(rest);
    let frames = if can_embed { "*" } else { "'none'" };
    let policy = format!(
        "sandbox allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox; \
         default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
         img-src 'self' data: https:; font-src 'self' data:; connect-src 'self'; \
         base-uri 'none'; form-action 'none'; frame-ancestors {frames}"
    );
    let headers: [(HeaderName, String); 4] = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8".into()),
        (header::CONTENT_SECURITY_POLICY, policy),
        // Ids of people can be in the address.
        (header::REFERRER_POLICY, "no-referrer".into()),
        (header::CACHE_CONTROL, "public, max-age=30".into()),
    ];
    (status, headers, html).into_response()
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}
