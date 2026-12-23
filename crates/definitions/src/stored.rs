//! The old way to read events, which scripts still use. New ones take the queries.

use std::collections::HashMap;

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::{Params, QueryOf};
use app_core::ids::TeamId;
use app_core::json::{Room, too_large};
use app_core::persons::Properties;
use app_core::query::{Freshness, QueryRequest};
use app_query::hogql::build::{eq, field};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, Uri};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

const TAG: &str = "events";
const MOST: u32 = 1_000;
const MAX_OFFSET: u32 = 50_000;
const COLUMNS: [&str; 6] = [
    "uuid",
    "event",
    "properties",
    "timestamp",
    "distinct_id",
    "elements_chain",
];
/// Tells from when the events are, if the request does not.
const DEFAULT_AFTER: &str = "x-posthog-events-default-after";

/// Empty ones count as not given.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Filters {
    /// Only events with this name.
    event: Option<String>,
    /// Only events of this person: its uuid or id.
    person_id: Option<String>,
    distinct_id: Option<String>,
    /// Only events that match this action.
    action_id: Option<String>,
    /// Property filters as JSON, in the format of insights.
    properties: Option<String>,
    /// Only events before this time. In 5 seconds, if not given.
    before: Option<String>,
    /// Only events after this time. 24 hours before `before`, if not given.
    after: Option<String>,
    /// `["-timestamp"]` for the newest first, which is the default, or `["timestamp"]`.
    #[serde(rename = "orderBy")]
    #[param(rename = "orderBy")]
    order_by: Option<String>,
    /// 100 if not given, and at most 1,000.
    #[param(value_type = Option<i64>)]
    limit: Option<String>,
    /// At most 50,000. The address in `next` is faster.
    #[param(value_type = Option<i64>)]
    offset: Option<String>,
    /// Adds the person of each event.
    #[param(value_type = Option<bool>)]
    include_person: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct EventPerson {
    is_identified: bool,
    /// Only one of them.
    distinct_ids: Vec<String>,
    /// Only `email`, `name` and `username`.
    #[schema(value_type = HashMap<String, Value>)]
    properties: Properties,
}

/// What was clicked, or an element around it.
#[derive(Debug, Default, PartialEq, Serialize, ToSchema)]
pub struct Element {
    /// Always null.
    event: Option<String>,
    text: Option<String>,
    tag_name: Option<String>,
    attr_class: Option<Vec<String>>,
    href: Option<String>,
    attr_id: Option<String>,
    nth_child: Option<i64>,
    nth_of_type: Option<i64>,
    #[schema(value_type = HashMap<String, Value>)]
    attributes: Properties,
    order: usize,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StoredEvent {
    id: String,
    distinct_id: String,
    #[schema(value_type = HashMap<String, Value>)]
    properties: Properties,
    event: String,
    /// In UTC.
    timestamp: String,
    /// Null unless `include_person` is set.
    person: Option<EventPerson>,
    elements: Vec<Element>,
    elements_chain: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StoredEvents {
    /// Address of the next page.
    next: Option<String>,
    results: Vec<StoredEvent>,
}

fn given(text: Option<&String>) -> Option<&str> {
    text.map(|text| text.trim()).filter(|text| !text.is_empty())
}

fn is_yes(text: Option<&String>) -> bool {
    given(text).is_some_and(|text| ["true", "1"].contains(&text.to_lowercase().as_str()))
}

fn number(name: &str, text: Option<&String>) -> Result<Option<u32>, ApiError> {
    let read = |text: &str| {
        let number = text.parse();
        number.map_err(|_| ApiError::invalid(name, "Must be a whole number, 0 or more."))
    };
    given(text).map(read).transpose()
}

/// A time with everything in it. Others, such as `-3d`, only the query can read.
fn time(text: &str) -> Option<DateTime<Utc>> {
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Some(time.to_utc());
    }
    let formats = ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"];
    let mut times = formats
        .iter()
        .map(|f| NaiveDateTime::parse_from_str(text, f));
    let time = times.find_map(Result::ok).or_else(|| {
        let date: NaiveDate = text.parse().ok()?;
        date.and_hms_opt(0, 0, 0)
    });
    time.map(|time| time.and_utc())
}

/// As PostHog writes it: without a fraction if there is none.
fn written(time: DateTime<Utc>) -> String {
    let format = match time.timestamp_subsec_micros() {
        0 => SecondsFormat::Secs,
        _ => SecondsFormat::Micros,
    };
    time.to_rfc3339_opts(format, false)
}

/// Runs an `EventsQuery`. Says if there are more events.
async fn find(
    context: &Context,
    team: TeamId,
    mut query: Value,
) -> Result<(Vec<StoredEvent>, bool), ApiError> {
    query["kind"] = "EventsQuery".into();
    query["select"] = json!(COLUMNS);
    let request = QueryRequest {
        query,
        filters_override: None,
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    let answer = context.query.run(team, request).await?;
    let rows = answer.results.as_array().into_iter().flatten();
    let mut room = Room::default();
    let rows = rows.map(|row| read(row, &mut room));
    Ok((rows.collect(), answer.has_more))
}

fn read(row: &Value, room: &mut Room) -> StoredEvent {
    let text = |index: usize| row[index].as_str().unwrap_or_default().to_owned();
    let properties = match &row[2] {
        Value::String(json) if !room.takes(json) => {
            serde_json::from_value(too_large()).unwrap_or_default()
        }
        Value::String(json) => serde_json::from_str(json).unwrap_or_default(),
        Value::Object(properties) => properties.clone(),
        _ => Map::new(),
    };
    let chain = text(5);
    let timestamp = text(3);
    StoredEvent {
        id: text(0),
        event: text(1),
        properties,
        timestamp: time(&timestamp).map_or(timestamp, written),
        distinct_id: text(4),
        person: None,
        elements: elements(&chain),
        elements_chain: chain,
    }
}

async fn add_persons(
    context: &Context,
    team: TeamId,
    events: &mut [StoredEvent],
) -> Result<(), ApiError> {
    let ids: Vec<&str> = events.iter().map(|event| &*event.distinct_id).collect();
    let rows: Vec<(String, bool, sqlx::types::Json<Properties>)> = sqlx::query_as(
        "SELECT d.distinct_id, p.is_identified, (
             SELECT coalesce(jsonb_object_agg(name, CASE jsonb_typeof(p.properties->name)
                 WHEN 'string' THEN to_jsonb(left(p.properties->>name, 1000))
                 ELSE p.properties->name END), '{}')
             FROM unnest(ARRAY['email', 'name', 'username']) AS name
             WHERE jsonb_typeof(p.properties->name) IN ('string', 'number', 'boolean'))
         FROM person_distinct_ids d JOIN persons p ON p.team_id = d.team_id AND p.id = d.person_id
         WHERE d.team_id = $1 AND d.distinct_id = ANY($2)",
    )
    .bind(team)
    .bind(ids)
    .fetch_all(&context.postgres)
    .await?;
    let persons: HashMap<_, _> = rows
        .into_iter()
        .map(|(id, is_identified, properties)| (id, (is_identified, properties.0)))
        .collect();
    for event in events {
        let person = persons.get(&event.distinct_id);
        event.person = person.map(|(is_identified, properties)| EventPerson {
            is_identified: *is_identified,
            distinct_ids: vec![event.distinct_id.clone()],
            properties: properties.clone(),
        });
    }
    Ok(())
}

/// The filters, without what the web app of PostHog adds to show them.
fn property_filters(text: &str) -> Result<Value, ApiError> {
    fn clean(filter: &mut Value) {
        match filter {
            Value::Array(filters) => filters.iter_mut().for_each(clean),
            Value::Object(filter) => {
                filter.remove("property_type");
                filter.remove("property_type_format");
                filter.get_mut("values").into_iter().for_each(clean);
            }
            _ => {}
        }
    }
    let mut filters: Value =
        serde_json::from_str(text).map_err(|_| ApiError::invalid("properties", "Must be JSON."))?;
    clean(&mut filters);
    Ok(filters)
}

/// Events, newest first. Kept for scripts: the query endpoint can do more.
#[utoipa::path(get, path = "/api/projects/{team_id}/events", operation_id = "listStoredEvents",
    tag = TAG, params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = StoredEvents), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(filters): QueryOf<Filters>,
    uri: Uri,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let team = TeamId(team);
    context
        .auth
        .team(&headers, team, Scope::read("query"))
        .await?;
    let limit = number("limit", filters.limit.as_ref())?;
    let limit = limit.unwrap_or(100).min(MOST);
    let offset = number("offset", filters.offset.as_ref())?.unwrap_or(0);
    if offset > MAX_OFFSET {
        return Err(ApiError::invalid("offset", "Must be at most 50000."));
    }
    let order: Option<Vec<String>> = given(filters.order_by.as_ref())
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| ApiError::invalid("orderBy", "Must be a JSON list."))?;
    let newest_first = order.is_none_or(|order| order == ["-timestamp"]);

    let before = given(filters.before.as_ref()).map(str::to_owned);
    let after = given(filters.after.as_ref()).map(str::to_owned);
    let default_after = match (&before, &after) {
        (_, Some(_)) => None,
        (None, None) => Some(Utc::now() + Duration::seconds(5)),
        (Some(before), None) => {
            // From the address of a next page.
            let text = before.split('|').next().unwrap_or_default();
            let hint = "Give `after` too, or a time such as 2026-01-31T10:00:00Z.";
            Some(time(text).ok_or_else(|| ApiError::invalid("before", hint))?)
        }
    };
    let default_after = default_after.map(|before| written(before - Duration::hours(24)));
    let after = after.or_else(|| default_after.clone()).unwrap_or_default();

    let mut query = json!({"after": after, "limit": limit, "offset": offset,
        "orderBy": [if newest_first { "timestamp DESC" } else { "timestamp ASC" }]});
    if let Some(before) = &before {
        query["before"] = json!(before);
    }
    if let Some(event) = given(filters.event.as_ref()) {
        query["event"] = json!(event);
    }
    if let Some(id) = given(filters.distinct_id.as_ref()) {
        query["where"] = json!([eq(field(["distinct_id"]), id).to_string()]);
    }
    if let Some(action) = given(filters.action_id.as_ref()) {
        query["actionId"] = json!(action);
    }
    if let Some(properties) = given(filters.properties.as_ref()) {
        query["properties"] = property_filters(properties)?;
    }
    let mut nobody = false;
    if let Some(id) = given(filters.person_id.as_ref()) {
        let uuid = match (id.parse::<Uuid>(), id.parse::<i64>()) {
            (Ok(uuid), _) => Some(uuid),
            (_, Ok(id)) => {
                sqlx::query_scalar("SELECT uuid FROM persons WHERE team_id = $1 AND id = $2")
                    .bind(team)
                    .bind(id)
                    .fetch_optional(&context.postgres)
                    .await?
            }
            _ => return Err(ApiError::invalid("person_id", "Must be a uuid or an id.")),
        };
        nobody = uuid.is_none();
        query["personId"] = json!(uuid);
    }
    let (mut results, has_more) = match nobody || limit == 0 {
        true => (vec![], false),
        false => find(&context, team, query).await?,
    };
    if is_yes(filters.include_person.as_ref()) {
        add_persons(&context, team, &mut results).await?;
    }
    let last = results.last().filter(|_| has_more);
    let next = last.and_then(|last| {
        // With the uuid, so that no event of the same moment is left out.
        let place = format!("{}|{}", last.timestamp, last.id);
        let (before, after) = match newest_first {
            true => (Some(place), after),
            false => (before, place),
        };
        next_page(&context, &uri, before, after)
    });
    let mut response = Json(StoredEvents { next, results }).into_response();
    if let Some(value) = default_after.and_then(|after| after.parse().ok()) {
        response.headers_mut().insert(DEFAULT_AFTER, value);
    }
    Ok(response)
}

/// The same request for another time.
fn next_page(
    context: &Context,
    uri: &Uri,
    before: Option<String>,
    after: String,
) -> Option<String> {
    let address = format!("{}{uri}", context.config.public_url.trim_end_matches('/'));
    let mut address: reqwest::Url = address.parse().ok()?;
    let pairs = address.query_pairs().into_owned();
    let pairs = pairs.filter(|(name, _)| !["before", "after", "offset"].contains(&name.as_str()));
    let mut pairs: Vec<_> = pairs.collect();
    pairs.extend(before.map(|before| ("before".to_owned(), before)));
    pairs.push(("after".to_owned(), after));
    address.query_pairs_mut().clear().extend_pairs(pairs);
    Some(address.to_string())
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Extras {
    /// Adds the person of the event.
    #[param(value_type = Option<bool>)]
    include_person: Option<String>,
}

/// One event by its uuid.
#[utoipa::path(get, path = "/api/projects/{team_id}/events/{uuid}",
    operation_id = "getStoredEvent", tag = TAG,
    params(("team_id" = i64, Path), ("uuid" = Uuid, Path), Extras),
    responses((status = 200, body = StoredEvent), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn read_one(
    State(context): State<Context>,
    Params((team, uuid)): Params<(i64, String)>,
    QueryOf(extras): QueryOf<Extras>,
    headers: HeaderMap,
) -> Result<Json<StoredEvent>, ApiError> {
    let team = TeamId(team);
    context
        .auth
        .team(&headers, team, Scope::read("query"))
        .await?;
    let uuid: Uuid = uuid.parse().map_err(|_| ApiError::Invalid {
        code: "invalid",
        detail: "Invalid UUID".into(),
        attr: None,
    })?;
    let is_it = eq(field(["uuid"]), uuid).to_string();
    let query = json!({"where": [is_it], "after": "all", "before": "2200-01-01", "limit": 1,
        "orderBy": ["timestamp DESC"]});
    let (mut found, _) = find(&context, team, query).await?;
    if is_yes(extras.include_person.as_ref()) {
        add_persons(&context, team, &mut found).await?;
    }
    found.pop().map(Json).ok_or(ApiError::NotFound)
}

/// Reads `a.button:href="/x"nth-child="1";div`, as `app_ingest::elements` writes it.
fn elements(chain: &str) -> Vec<Element> {
    let mut parts = vec![];
    let (mut start, mut is_quoted, mut last) = (0, false, ' ');
    for (at, c) in chain.char_indices() {
        if c == '"' && !(is_quoted && last == '\\') {
            is_quoted = !is_quoted;
        } else if !is_quoted && (c == ';' || c.is_whitespace()) {
            parts.push(&chain[start..at]);
            start = at + c.len_utf8();
        }
        last = c;
    }
    parts.push(&chain[start..]);
    let parts = parts.into_iter().filter(|part| !part.is_empty());
    parts
        .enumerate()
        .map(|(order, part)| element(part, order))
        .collect()
}

fn element(text: &str, order: usize) -> Element {
    // A class can have a colon too.
    let is_key = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let mut colons = text.match_indices(':').map(|(at, _)| at);
    let colon = colons.find(|at| text[at + 1..].trim_start_matches(is_key).starts_with('='));
    let (tag, mut rest) = match colon {
        Some(at) => (&text[..at], &text[at + 1..]),
        None => (text, ""),
    };
    let mut element = Element {
        order,
        ..Element::default()
    };
    let (name, classes) = match tag.split_once('.') {
        Some((name, classes)) => (name, Some(classes)),
        None => (tag, None),
    };
    element.tag_name = (!tag.is_empty()).then(|| name.to_owned());
    element.attr_class = classes.map(|classes| {
        let classes = classes.split('.').filter(|class| !class.is_empty());
        classes.map(str::to_owned).collect()
    });
    while let Some((key, after)) = rest.split_once("=\"") {
        let mut quotes = after.match_indices('"').map(|(at, _)| at);
        let Some(end) = quotes.find(|at| !after[..*at].ends_with('\\')) else {
            break;
        };
        let value = after[..end].to_owned();
        rest = &after[end + 1..];
        match key {
            "text" => element.text = Some(value),
            "href" => element.href = Some(value),
            "attr_id" => element.attr_id = Some(value),
            "nth-child" => element.nth_child = value.parse().ok(),
            "nth-of-type" => element.nth_of_type = value.parse().ok(),
            "" => {}
            key => {
                element.attributes.insert(key.to_owned(), value.into());
            }
        }
    }
    element
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_elements() {
        let chain = r#"a.big.md:w-4:attr__data-x="1;2"href="/a b"nth-child="2"nth-of-type="x"text="say \"hi\"";div;"#;
        let found = elements(chain);
        assert_eq!(found.len(), 2);
        let link = serde_json::to_value(&found[0]).unwrap_or_default();
        assert_eq!(
            link,
            json!({"event": null, "text": "say \\\"hi\\\"", "tag_name": "a",
                "attr_class": ["big", "md:w-4"], "href": "/a b", "attr_id": null, "nth_child": 2,
                "nth_of_type": null, "attributes": {"attr__data-x": "1;2"}, "order": 0})
        );
        assert_eq!(
            (found[1].tag_name.as_deref(), found[1].order),
            (Some("div"), 1)
        );
        assert_eq!(elements(""), []);
        // Not closed: nothing is read past its end.
        assert_eq!(elements("a:text=\"x").len(), 1);
    }
}
