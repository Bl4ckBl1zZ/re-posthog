//! Events as they arrive, as server-sent events.

use std::convert::Infallible;
use std::time::Duration;

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use app_core::live::LiveEvent;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse as _, Response};
use chrono::{DateTime, Utc};
use futures::{StreamExt as _, stream};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use tokio::sync::Semaphore;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

/// Open pages.
static READERS: Semaphore = Semaphore::const_new(100);
/// The app gives up after 60 seconds of silence.
const COMMENT: Duration = Duration::from_secs(15);
/// Then the client connects again, and its access is checked again.
const MAX_TIME: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Filter {
    /// Only events with this name.
    event: Option<String>,
    /// Only events with this distinct id.
    distinct_id: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct LiveEventBody {
    uuid: Uuid,
    event: String,
    distinct_id: String,
    timestamp: DateTime<Utc>,
    #[schema(value_type = Object)]
    properties: Box<RawValue>,
}

impl Filter {
    fn matches(&self, event: &LiveEvent) -> bool {
        let fits = |wanted: &Option<String>, value: &str| {
            let wanted = wanted.as_deref().filter(|wanted| !wanted.is_empty());
            wanted.is_none_or(|wanted| wanted == value)
        };
        fits(&self.event, &event.event) && fits(&self.distinct_id, &event.distinct_id)
    }
}

/// Events as they are stored. A slow reader misses some.
#[utoipa::path(get, path = "/api/projects/{team_id}/live_events/", operation_id = "liveEvents",
    params(("team_id" = i64, Path), Filter),
    responses((status = 200, body = LiveEventBody, content_type = "text/event-stream"),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 503, body = ErrorBody)))]
async fn live_events(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    Query(filter): Query<Filter>,
) -> Result<Response, ApiError> {
    let access = context
        .auth
        .team(&headers, team, Scope::read("query"))
        .await?;
    let place = READERS.try_acquire().map_err(|_| {
        ApiError::Unavailable("Too many live views are open. Try again in a moment.".into())
    })?;
    let team = access.team.id;
    let events = context.live.subscribe(team);
    let end = Instant::now() + MAX_TIME;
    let state = (events, filter, place);
    let events = stream::unfold(state, move |(mut events, filter, place)| async move {
        loop {
            let next = tokio::time::timeout_at(end, events.recv()).await;
            let event = match next {
                Ok(Ok(event)) => event,
                Ok(Err(RecvError::Lagged(_))) => continue,
                Ok(Err(RecvError::Closed)) | Err(_) => return None,
            };
            if !filter.matches(&event) {
                continue;
            }
            // As text, since a large event needs many times its size as values.
            let Ok(properties) = serde_json::from_str(&event.properties) else {
                continue;
            };
            let body = LiveEventBody {
                uuid: event.uuid,
                event: event.event.to_string(),
                distinct_id: event.distinct_id.to_string(),
                timestamp: event.timestamp,
                properties,
            };
            let Ok(message) = Event::default().json_data(&body) else {
                continue;
            };
            return Some((Ok::<_, Infallible>(message), (events, filter, place)));
        }
    });
    let events = Sse::new(events.fuse()).keep_alive(KeepAlive::new().interval(COMMENT));
    // Nginx would keep the events back until it has enough of them.
    Ok(([("x-accel-buffering", "no")], events).into_response())
}

pub(crate) fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new().routes(routes!(live_events))
}
