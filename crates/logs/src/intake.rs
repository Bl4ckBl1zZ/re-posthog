//! `/i/v1/logs` and `/i/v1/traces`, also without `/i`, as at PostHog. An upload is
//! checked, and answered once it is safe in the disk log.

use std::sync::Arc;
use std::time::Duration;

use app_capture::{UploadError, UploadLimits, Uploads, token_problem};
use app_core::context::Context;
use app_core::log::{LogError, Stream};
use axum::Json;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use chrono::Utc;
use serde_json::json;
use utoipa_axum::router::OpenApiRouter;
use uuid::Uuid;

use crate::record::{Head, Signal};
use crate::{repeats, rows};
use crate::settings::Usage;

pub const LIMITS: UploadLimits = UploadLimits {
    sent: 8 * 1024 * 1024,
    decoded: 16 * 1024 * 1024,
    copies: 4,
};
/// Memory for all uploads together.
const IN_FLIGHT: usize = 96 * 1024 * 1024;
/// Rows repeat what their source says, so a small body can become very large.
pub const MAX_ROW_BYTES: usize = 64 * 1024 * 1024;
/// As in PostHog, timestamps are at most a day old, unless the address allows more.
const MAX_BACKFILL_DAYS: u32 = 90;
/// Then the token counts as good: what cannot be checked is taken.
const TEAM_TIME: Duration = Duration::from_secs(2);

struct Shared {
    uploads: Uploads,
    usage: Usage,
}

/// The paths are not in the OpenAPI document, because only SDKs use them.
pub fn routes() -> OpenApiRouter<Context> {
    let shared = Arc::new(Shared {
        uploads: Uploads::new(app_capture::Settings {
            in_flight_bytes: IN_FLIGHT,
            ..app_capture::Settings::default()
        }),
        usage: Usage::default(),
    });
    let mut router = OpenApiRouter::new();
    for (path, signal) in [("logs", Signal::Logs), ("traces", Signal::Traces)] {
        for prefix in ["/v1", "/i/v1"] {
            for slash in ["", "/"] {
                let shared = Arc::clone(&shared);
                let handle = move |State(context): State<Context>, request: Request| async move {
                    // Goes on if the client leaves: the upload is complete.
                    let work = tokio::spawn(receive(context, shared, signal, request));
                    match work.await {
                        Ok(Ok(response)) => response,
                        Ok(Err(refusal)) => refusal.into_response(),
                        Err(_) => Refusal::busy().into_response(),
                    }
                };
                // Only here for the `Allow` header: the CORS layer answers.
                let methods = post(handle).options(async || {});
                router = router.route(&format!("{prefix}/{path}{slash}"), methods);
            }
        }
    }
    router.layer(app_capture::cors([Method::POST, Method::OPTIONS]))
}

#[derive(Debug)]
struct Refusal {
    status: StatusCode,
    text: String,
    retry_after: Option<HeaderValue>,
}

impl Refusal {
    fn new(status: StatusCode, text: impl Into<String>) -> Self {
        Self {
            status,
            text: text.into(),
            retry_after: None,
        }
    }

    fn bad(text: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, text)
    }

    fn busy() -> Self {
        Self {
            retry_after: Some(HeaderValue::from_static("30")),
            ..Self::new(StatusCode::SERVICE_UNAVAILABLE, "Try again later.")
        }
    }

    fn too_large(limit: usize) -> Self {
        let text = format!("The request is over {limit} bytes. Send fewer records per request.");
        Self::new(StatusCode::PAYLOAD_TOO_LARGE, text)
    }
}

impl From<UploadError> for Refusal {
    fn from(error: UploadError) -> Self {
        match error {
            UploadError::TooLarge(limit) => Self::too_large(limit),
            UploadError::Busy => Self::busy(),
            UploadError::Broken(why) => Self::bad(why),
        }
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let body = Json(json!({"error": self.text}));
        let mut response = (self.status, body).into_response();
        if let Some(value) = self.retry_after {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        response
    }
}

fn token(headers: &HeaderMap, query: &[(String, String)]) -> Result<String, Refusal> {
    let header = headers.get(header::AUTHORIZATION);
    let header = header.and_then(|value| value.to_str().ok()).map(|value| {
        let bearer = value
            .get(..7)
            .filter(|word| word.eq_ignore_ascii_case("bearer "));
        bearer.map_or(value, |_| &value[7..]).trim()
    });
    let query = || query.iter().find(|(name, _)| name == "token");
    let token = header.filter(|token| !token.is_empty());
    let token = token.or_else(|| query().map(|(_, token)| token.as_str()));
    let refuse = |text: String| Err(Refusal::new(StatusCode::UNAUTHORIZED, text));
    let Some(token) = token.filter(|token| !token.is_empty()) else {
        return refuse("No token provided".into());
    };
    if let Some(problem) = token_problem(token) {
        return refuse(format!(
            "Invalid project API key ({problem}). Use the project API key from the settings of your project."
        ));
    }
    Ok(token.to_owned())
}

fn max_age(query: &[(String, String)]) -> Result<u32, Refusal> {
    let Some((_, days)) = query.iter().find(|(name, _)| name == "backfill_days") else {
        return Ok(1);
    };
    let days = days.parse().ok();
    days.filter(|days| (1..=MAX_BACKFILL_DAYS).contains(days))
        .ok_or_else(|| Refusal::bad(format!("backfill_days must be 1 to {MAX_BACKFILL_DAYS}.")))
}

async fn receive(
    context: Context,
    shared: Arc<Shared>,
    signal: Signal,
    request: Request,
) -> Result<Response, Refusal> {
    let (head, body) = request.into_parts();
    let query = head.uri.query();
    let pairs: Vec<(String, String)> = form_urlencoded::parse(query.unwrap_or_default().as_bytes())
        .into_owned()
        .collect();
    if app_capture::is_mirrored(&head.headers) {
        return Err(Refusal::bad(app_capture::MIRRORED));
    }
    let token = token(&head.headers, &pairs)?;
    let max_age_days = max_age(&pairs)?;
    let team = context.teams.by_token(&token);
    let team = match tokio::time::timeout(TEAM_TIME, team).await {
        Ok(Ok(None)) => {
            let text = "No project has this API key.";
            return Err(Refusal::new(StatusCode::UNAUTHORIZED, text));
        }
        Ok(Ok(team)) => team,
        // Not known now. The consumer finds out.
        Ok(Err(_)) | Err(_) => None,
    };

    let record = move |body: &[u8]| {
        let estimate = rows::estimate(signal, body).map_err(|error| {
            Refusal::bad(format!(
                "This is not a valid OpenTelemetry request: {error}"
            ))
        })?;
        let row_bytes = estimate.row_bytes;
        if row_bytes > MAX_ROW_BYTES {
            return Err(Refusal::too_large(MAX_ROW_BYTES));
        }
        if row_bytes == 0 {
            return Ok(None);
        }
        let head = Head {
            id: if estimate.is_unique {
                repeats::id_of(&token, signal, max_age_days, body)
            } else {
                Uuid::new_v4()
            },
            is_by_content: estimate.is_unique,
            token,
            signal,
            received_at: Utc::now(),
            max_age_days,
            row_bytes,
            body_bytes: body.len(),
        };
        let record = head.encode(body).map_err(|error| {
            tracing::error!(%error, "cannot make a record of logs");
            Refusal::busy()
        })?;
        Ok(Some((record, row_bytes)))
    };
    let read = shared
        .uploads
        .read(&head.headers, query, body, LIMITS, record);
    let (record, _memory) = read.await?;
    if let Some((record, bytes)) = record? {
        if let Some(team) = &team
            && shared.usage.is_over(&context, team, bytes).await
        {
            let text = "The daily limit of this project for logs and traces is reached.";
            return Err(Refusal {
                retry_after: Some(HeaderValue::from_static("300")),
                ..Refusal::new(StatusCode::TOO_MANY_REQUESTS, text)
            });
        }
        if let Err(error) = context.log.append(Stream::Logs, vec![record]).await {
            if let LogError::TooLarge { max, .. } = error {
                return Err(Refusal::too_large(max));
            }
            tracing::warn!(%error, "the log did not take an upload of logs");
            return Err(Refusal::busy());
        }
        if let Some(team) = &team {
            shared.usage.add(team.id, bytes);
        }
    }
    // Clients that send protobuf cannot read JSON.
    let kind = head.headers.get(header::CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok()?.split(';').next());
    const PROTOBUF: &str = "application/x-protobuf";
    Ok(match kind {
        Some(kind) if kind.trim().eq_ignore_ascii_case(PROTOBUF) => {
            ([(header::CONTENT_TYPE, PROTOBUF)], "").into_response()
        }
        _ => Json(json!({})).into_response(),
    })
}
