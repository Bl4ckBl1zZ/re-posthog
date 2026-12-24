//! What the event filter of an environment would drop. A dropped event is gone for good, so
//! people see this before they turn a filter on.

use app_core::auth::Scope;
use app_core::clickhouse::{self, Statement};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::event_filter::{EventFilter, Field, Operator};
use app_core::http::{Input, Params};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Semaphore;
use utoipa::ToSchema;

/// As for queries: a filter can ask whether there is a certain distinct id.
const READ: Scope = Scope::read("query");
/// Far more than the editor allows.
const MAX_CONDITIONS: usize = 100;
/// All values together. They go into the address of the request to ClickHouse.
const MAX_TEXT: usize = 15_000;
const MAX_NAMES: usize = 10;

static ROOM: Semaphore = Semaphore::const_new(2);

#[derive(Debug, Deserialize, ToSchema)]
pub struct TryFilter {
    /// In the form of the setting `event_filter`.
    #[schema(value_type = Object)]
    filter: Value,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct WouldDrop {
    /// Events that arrived in the last 24 hours and are stored.
    total: u64,
    /// Those of them that the filter fits.
    dropped: u64,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct DroppedName {
    event: String,
    total: u64,
    dropped: u64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FilterTrial {
    #[serde(flatten)]
    all: WouldDrop,
    /// The names with the most of them.
    events: Vec<DroppedName>,
}

/// A condition of ClickHouse. The values are parameters `p0`, `p1` and so on.
fn condition(filter: &EventFilter, values: &mut Vec<String>) -> String {
    match filter {
        EventFilter::Condition {
            field,
            operator,
            value,
        } => {
            let field = match field {
                Field::EventName => "event",
                Field::DistinctId => "distinct_id",
            };
            let place = format!("{{p{}:String}}", values.len());
            values.push(value.clone());
            match operator {
                Operator::Exact => format!("{field} = {place}"),
                Operator::Contains => format!("position({field}, {place}) > 0"),
            }
        }
        // Without children it drops nothing, as at ingestion.
        EventFilter::And { children } => join(children, " AND ", values),
        EventFilter::Or { children } => join(children, " OR ", values),
        EventFilter::Not { child } => format!("NOT ({})", condition(child, values)),
    }
}

fn join(children: &[EventFilter], word: &str, values: &mut Vec<String>) -> String {
    if children.is_empty() {
        return "false".into();
    }
    let parts = children.iter().map(|child| condition(child, values));
    let parts: Vec<_> = parts.map(|part| format!("({part})")).collect();
    parts.join(word)
}

fn unavailable(error: clickhouse::Error) -> ApiError {
    if error.is_temporary() {
        tracing::warn!("events for a filter were not counted");
        return ApiError::Unavailable("Counting took too long. Try again in a moment.".into());
    }
    ApiError::internal(error)
}

/// Counts what a filter would have dropped in the last day. Changes nothing.
#[utoipa::path(post, path = "/api/projects/{team_id}/event_filter/try",
    operation_id = "tryEventFilter", tag = "ingestion_warnings",
    params(("team_id" = i64, Path)), request_body = TryFilter,
    responses((status = 200, body = FilterTrial), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 503, body = ErrorBody)))]
pub async fn try_filter(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(input): Input<TryFilter>,
) -> Result<Json<FilterTrial>, ApiError> {
    let access = context.auth.team(&headers, TeamId(team), READ).await?;
    let filter = EventFilter::parse(&input.filter);
    let filter = filter.ok_or_else(|| ApiError::invalid("filter", "This is not a filter."))?;
    let mut values = Vec::new();
    let condition = condition(&filter, &mut values);
    let text: usize = values.iter().map(String::len).sum();
    if values.len() > MAX_CONDITIONS || text > MAX_TEXT {
        return Err(ApiError::invalid("filter", "This filter is too long."));
    }
    let statement = |sql: String| -> Statement<'_> {
        let statement = context
            .clickhouse_read
            .statement(sql)
            .setting("output_format_json_quote_64bit_integers", 0)
            .setting("max_memory_usage", 1_u64 << 30)
            .timeout(std::time::Duration::from_secs(30))
            .param("team", access.team.id);
        let values = values.iter().enumerate();
        values.fold(statement, |statement, (index, value)| {
            statement.param(&format!("p{index}"), value)
        })
    };
    // By the time of arrival, since that is when a filter looks at an event.
    let from = "FROM events WHERE team_id = {team:Int64} AND created_at >= now() - INTERVAL 1 DAY";
    let _turn = clickhouse::turn(&ROOM).await?;
    let all = statement(format!(
        "SELECT count() AS total, countIf({condition}) AS dropped {from}"
    ));
    let all: Vec<WouldDrop> = all.rows().await.map_err(unavailable)?;
    let all = all.into_iter().next().unwrap_or(WouldDrop {
        total: 0,
        dropped: 0,
    });
    let events = if all.dropped == 0 {
        Vec::new()
    } else {
        let names = statement(format!(
            "SELECT event, count() AS total, countIf({condition}) AS dropped {from}
             GROUP BY event HAVING dropped > 0 ORDER BY dropped DESC, event LIMIT {MAX_NAMES}"
        ));
        names.rows().await.map_err(unavailable)?
    };
    Ok(Json(FilterTrial { all, events }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn values_never_reach_the_text() {
        let one = |field: &str, operator: &str, value: &str| {
            json!({"type": "condition", "field": field, "operator": operator, "value": value})
        };
        let filter = json!({"type": "or", "children": [
            one("event_name", "exact", "it's"),
            {"type": "not", "child": {"type": "and", "children": [
                one("distinct_id", "contains", "') OR 1"),
                {"type": "or", "children": []},
            ]}},
        ]});
        let filter = EventFilter::parse(&filter).unwrap();
        let mut values = Vec::new();
        assert_eq!(
            condition(&filter, &mut values),
            "(event = {p0:String}) OR (NOT ((position(distinct_id, {p1:String}) > 0) AND (false)))"
        );
        assert_eq!(values, ["it's", "') OR 1"]);
    }
}
