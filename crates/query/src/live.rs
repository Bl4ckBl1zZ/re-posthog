//! Events as they arrive, as server-sent events.

use std::collections::HashMap;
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
use serde_json::{Map, Value};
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
    /// Only events with these properties: a JSON object with names and values. A list has
    /// the values that all are right.
    properties: Option<String>,
}

/// Names of properties, and the values that are right.
type Wanted = Vec<(String, Vec<Value>)>;

fn wanted(text: Option<&str>) -> Result<Wanted, ApiError> {
    let Some(text) = text.filter(|text| !text.is_empty()) else {
        return Ok(vec![]);
    };
    let wanted: Map<String, Value> = serde_json::from_str(text)
        .map_err(|_| ApiError::invalid("properties", "Must be a JSON object."))?;
    let wanted = wanted.into_iter().map(|(name, value)| match value {
        Value::Array(values) => (name, values),
        value => (name, vec![value]),
    });
    Ok(wanted.collect())
}

/// Text and numbers are the same if they look the same, as in the filters of queries.
fn has(properties: &str, wanted: &Wanted) -> bool {
    /// Only the names that matter are read as values, since an event can be large.
    fn is_one_of(value: &RawValue, values: &[Value]) -> bool {
        let Ok(value) = serde_json::from_str::<Value>(value.get()) else {
            return false;
        };
        let text = |value: &Value| match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        values.iter().any(|other| text(other) == text(&value))
    }
    if wanted.is_empty() {
        return true;
    }
    let Ok(properties) = serde_json::from_str::<HashMap<String, &RawValue>>(properties) else {
        return false;
    };
    wanted.iter().all(|(name, values)| {
        let value = properties.get(name);
        values.is_empty() || value.is_some_and(|value| is_one_of(value, values))
    })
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
        (status = 400, body = ErrorBody), (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody), (status = 503, body = ErrorBody)))]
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
    let wanted = wanted(filter.properties.as_deref())?;
    let place = READERS.try_acquire().map_err(|_| {
        ApiError::Unavailable("Too many live views are open. Try again in a moment.".into())
    })?;
    let team = access.team.id;
    let events = context.live.subscribe(team);
    let end = Instant::now() + MAX_TIME;
    let state = (events, filter, wanted, place);
    let events = stream::unfold(
        state,
        move |(mut events, filter, wanted, place)| async move {
            loop {
                let next = tokio::time::timeout_at(end, events.recv()).await;
                let event = match next {
                    Ok(Ok(event)) => event,
                    Ok(Err(RecvError::Lagged(_))) => continue,
                    Ok(Err(RecvError::Closed)) | Err(_) => return None,
                };
                if !filter.matches(&event) || !has(&event.properties, &wanted) {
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
                return Some((
                    Ok::<_, Infallible>(message),
                    (events, filter, wanted, place),
                ));
            }
        },
    );
    let events = Sse::new(events.fuse()).keep_alive(KeepAlive::new().interval(COMMENT));
    // Nginx would keep the events back until it has enough of them.
    Ok(([("x-accel-buffering", "no")], events).into_response())
}

pub(crate) fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new().routes(routes!(live_events))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn properties_must_be_the_same() {
        let event = r#"{"$browser":"Chrome","price":5,"is_new":true,"deep":{"a":1}}"#;
        for (filter, fits) in [
            ("", true),
            ("{}", true),
            (r#"{"$browser":"Chrome"}"#, true),
            (r#"{"$browser":["Safari","Chrome"],"price":"5"}"#, true),
            (r#"{"is_new":"true"}"#, true),
            (r#"{"$browser":"chrome"}"#, false),
            (r#"{"$browser":"Chrome","price":6}"#, false),
            (r#"{"other":""}"#, false),
            (r#"{"$browser":[]}"#, true),
        ] {
            assert_eq!(has(event, &wanted(Some(filter)).unwrap()), fits, "{filter}");
        }
        assert!(wanted(Some("[1]")).is_err());
        assert!(wanted(Some("x")).is_err());
    }
}
