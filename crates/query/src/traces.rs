//! `TracesQuery`, `TraceQuery` and `SessionQuery`: AI traces in PostHog's format.
//!
//! First come the ids of the traces, then their numbers, and then the events. Prompts are
//! read only for the traces that are shown. If all of them together are too large, the events
//! come without them.

use std::collections::{BTreeMap, HashMap};

use app_core::error::ApiError;
use app_core::json::{Room, too_large};
use app_core::query::{QueryRequest, QueryResponse};
use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::engine::{Engine, Target, read};
use crate::execute::{TOO_LARGE, TOO_MUCH_MEMORY};
use crate::hogql::PROPERTY_COLUMNS;
use crate::insights::DateInput;

pub(crate) const KINDS: [&str; 3] = ["TracesQuery", "TraceQuery", "SessionQuery"];

const EVENTS: &str = "event IN ('$ai_span', '$ai_generation', '$ai_embedding', '$ai_metric', \
    '$ai_feedback', '$ai_trace')";
const CALLS: &str = "event IN ('$ai_generation', '$ai_embedding')";
/// PostHog's: a trace can begin a bit before the range, and end a bit after it.
const AROUND: TimeDelta = TimeDelta::minutes(10);
/// A trace that is opened can have gone on for this long after the range.
const AFTER: TimeDelta = TimeDelta::days(7);
const MAX_TRACES: u32 = 1000;
const MAX_EVENTS: u32 = 50_000;
/// Marks an event whose large properties are missing here.
const LEFT_OUT: &str = "$ai_texts_left_out";

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Node {
    date_range: Option<DateInput>,
    limit: Option<u32>,
    offset: Option<u32>,
    filter_test_accounts: Option<bool>,
    filter_support_traces: Option<bool>,
    properties: Value,
    person_id: Option<String>,
    group_key: Option<String>,
    group_type_index: Option<u8>,
    random_order: Option<bool>,
    search_term: Option<String>,
    trace_id: Option<String>,
    events_limit: Option<u32>,
    session_id: Option<String>,
}

/// Rows with the names of their columns.
struct Table {
    rows: Vec<BTreeMap<String, Value>>,
    is_cached: bool,
    at: DateTime<Utc>,
}

struct Reader<'a> {
    engine: &'a Engine,
    target: &'a Target,
    request: &'a QueryRequest,
    node: &'a Node,
}

impl Reader<'_> {
    async fn rows(&self, sql: String, values: Value, filtered: bool) -> Result<Table, ApiError> {
        let filters = match filtered {
            true => json!({"properties": self.node.properties,
                "filterTestAccounts": self.node.filter_test_accounts}),
            false => Value::Null,
        };
        let node =
            json!({"kind": "HogQLQuery", "query": sql, "values": values, "filters": filters});
        // Laid over the node already.
        let request = QueryRequest {
            filters_override: None,
            variables_override: None,
            ..self.request.clone()
        };
        let engine = self.engine;
        // Filters can have SQL that somebody typed.
        let own_columns = !filtered;
        let answer = engine
            .hogql_with(self.target, &node, &request, own_columns)
            .await;
        let answer = answer.map_err(|error| match error {
            // Not that of the author: they did not write the SQL.
            ApiError::Invalid {
                code: "invalid_hogql",
                ..
            } => {
                let text = "The query does not fit the data. Check its filters.";
                ApiError::invalid("query", text)
            }
            other => other,
        })?;
        let columns = answer.columns.unwrap_or_default();
        let named = |row: &Value| {
            let values = row.as_array().cloned().unwrap_or_default();
            columns.iter().cloned().zip(values).collect()
        };
        Ok(Table {
            rows: answer
                .results
                .as_array()
                .into_iter()
                .flatten()
                .map(named)
                .collect(),
            is_cached: answer.is_cached,
            at: answer.calculated_at,
        })
    }

    /// The range of the query, 7 days by default as in PostHog.
    fn range(&self) -> Result<(DateTime<Utc>, DateTime<Utc>), ApiError> {
        let input = self.node.date_range.clone().unwrap_or_default();
        let from = input.date_from.as_deref().unwrap_or("-7d");
        let explicit = input.explicit_date == Some(true);
        let clock = &self.target.clock;
        let range = clock.range(Some(from), input.date_to.as_deref(), explicit);
        let range =
            range.map_err(|text| ApiError::invalid("query", format!("`{text}` is not a date.")))?;
        let first = DateTime::from_timestamp(0, 0).unwrap_or_default();
        // A clock that is ahead is common.
        let last = clock.now + TimeDelta::days(1);
        Ok((range.from.unwrap_or(first), range.to.unwrap_or(last)))
    }

    fn time(&self, time: DateTime<Utc>) -> String {
        let time = time.with_timezone(&self.target.clock.timezone);
        time.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
    }
}

/// Finds text also if it has `%` or `_`.
fn pattern(text: &str) -> String {
    let text = text.replace('\\', "\\\\");
    format!("%{}%", text.replace('%', "\\%").replace('_', "\\_"))
}

/// Text that holds JSON becomes the JSON, if there is room.
fn parsed(value: Value, room: &mut Room) -> Value {
    match value {
        Value::String(text) if !room.takes(&text) => too_large(),
        Value::String(text) if text.is_empty() => Value::Null,
        Value::String(text) => serde_json::from_str(&text).unwrap_or(Value::String(text)),
        other => other,
    }
}

/// Whether the texts are too large to be read together.
fn is_too_large(error: &ApiError) -> bool {
    let limits = [TOO_MUCH_MEMORY, TOO_LARGE];
    matches!(error, ApiError::Invalid { detail, .. } if limits.contains(&detail.as_str()))
}

/// The columns of [`small_properties`]: all but the texts, and what SDKs need for themselves.
fn small_columns() -> String {
    let own = PROPERTY_COLUMNS
        .iter()
        .filter(|(name, _)| name.starts_with('$'));
    let own = own.map(|(name, column)| format!(", properties.{name} AS {column}"));
    format!(
        "events.p_custom AS custom, events.p_dollar AS dollar{}",
        own.collect::<String>()
    )
}

fn small_properties(row: &mut BTreeMap<String, Value>, room: &mut Room) -> Value {
    let mut all = Map::new();
    for name in ["custom", "dollar"] {
        if let Value::Object(more) = parsed(row.remove(name).unwrap_or_default(), room) {
            all.extend(more);
        }
    }
    for (name, column) in PROPERTY_COLUMNS {
        let value = match row.remove(column) {
            None | Some(Value::Null) => continue,
            // The columns have everything as text.
            Some(Value::String(text)) if name == "$ai_is_error" => match text.parse::<bool>() {
                Ok(is_error) => is_error.into(),
                Err(_) => text.into(),
            },
            Some(value) => value,
        };
        all.insert(name.into(), value);
    }
    all.insert(LEFT_OUT.into(), true.into());
    all.into()
}

/// Some SDKs send numbers as text.
fn properties(value: Value, room: &mut Room) -> Value {
    let Value::Object(mut map) = parsed(value, room) else {
        return json!({});
    };
    for (key, value) in &mut map {
        let is_number = key.starts_with("$ai_")
            && ["_tokens", "_usd", "_latency", "_count", "_status"]
                .iter()
                .any(|end| key.ends_with(end));
        if let (true, Some(text)) = (is_number, value.as_str())
            && let Ok(Value::Number(number)) = serde_json::from_str(text)
        {
            *value = number.into();
        }
    }
    map.into()
}

fn totals() -> String {
    let number = |name: &str| format!("toFloat(properties.{name})");
    // 0 is a number that was sent, and nothing is nothing.
    let sum = |name: &str| {
        let value = number(name);
        format!(
            "if(countIf({value} IS NOT NULL AND {CALLS}) > 0, \
             round(sumIf({value}, {CALLS}), 10), NULL)"
        )
    };
    let latency = number("$ai_latency");
    let name = "nullIf(coalesce(nullIf(properties.$ai_span_name, ''), \
        nullIf(properties.$ai_trace_name, '')), '')";
    format!(
        "SELECT properties.$ai_trace_id AS id, \
            anyIf(properties.$ai_session_id, properties.$ai_session_id != '') AS session, \
            min(timestamp) AS started, \
            argMinIf(distinct_id, timestamp, event = '$ai_trace') AS trace_person, \
            argMin(distinct_id, timestamp) AS first_person, \
            maxIf({latency}, event = '$ai_trace' AND {latency} > 0) AS trace_latency, \
            countIf({latency} > 0 AND event != '$ai_generation') AS other_latencies, \
            sumIf({latency}, event = '$ai_generation' AND {latency} > 0) AS call_latency, \
            sumIf({latency}, properties.$ai_parent_id IS NULL \
                OR properties.$ai_parent_id = properties.$ai_trace_id) AS top_latency, \
            {input_tokens} AS input_tokens, {output_tokens} AS output_tokens, \
            {input} AS input_cost, {output} AS output_cost, {request} AS request_cost, \
            {search} AS search_cost, {total} AS total_cost, \
            argMinIf({name}, timestamp, event = '$ai_trace' AND {name} IS NOT NULL) AS trace_name, \
            argMinIf({name}, timestamp, {name} IS NOT NULL) AS first_name, \
            countIf(properties.$ai_error IS NOT NULL OR properties.$ai_is_error = 'true') AS errors, \
            max(properties.ai_support_impersonated = 'true') AS is_support, \
            groupArrayIf(properties.$ai_tools_called, event = '$ai_generation' \
                AND properties.$ai_tools_called != '') AS tools \
         FROM events WHERE {EVENTS} AND timestamp >= {{from}} AND timestamp <= {{to}} \
             AND properties.$ai_trace_id IN {{ids}} \
         GROUP BY id ORDER BY started DESC, id LIMIT {MAX_TRACES}",
        input_tokens = sum("$ai_input_tokens"),
        output_tokens = sum("$ai_output_tokens"),
        input = sum("$ai_input_cost_usd"),
        output = sum("$ai_output_cost_usd"),
        request = sum("$ai_request_cost_usd"),
        search = sum("$ai_web_search_cost_usd"),
        total = sum("$ai_total_cost_usd"),
    )
}

fn latency(row: &BTreeMap<String, Value>) -> Value {
    let number = |name: &str| row.get(name).and_then(Value::as_f64).unwrap_or(0.0);
    // That of the trace has all others in it.
    let value = match (number("trace_latency"), number("call_latency")) {
        (own, _) if own > 0.0 => own,
        (_, calls) if number("other_latencies") == 0.0 && calls > 0.0 => calls,
        _ => number("top_latency"),
    };
    // As ClickHouse rounds, and so PostHog.
    json!((value * 100.0).round_ties_even() / 100.0)
}

/// One `LLMTrace`. Fields without a value are left out.
fn trace(mut row: BTreeMap<String, Value>, events: Vec<Value>, room: &mut Room) -> Value {
    let latency = latency(&row);
    let is_support = row.get("is_support");
    let is_support = json!(is_support == Some(&json!(true)) || is_support == Some(&json!(1)));
    let mut take = |name: &str| row.remove(name).unwrap_or_default();
    let first = |values: [Value; 2]| {
        let [one, other] = values;
        if one.is_null() || one == "" {
            other
        } else {
            one
        }
    };
    let mut tools: Vec<String> = vec![];
    if let Value::Array(lists) = take("tools") {
        let names = lists.iter().filter_map(Value::as_str);
        for name in names.flat_map(|list| list.split(',')) {
            if !name.is_empty() && !tools.iter().any(|tool| tool == name) {
                tools.push(name.to_owned());
            }
        }
    }
    let mut all = Map::new();
    for (name, value) in [
        ("id", take("id")),
        ("aiSessionId", first([take("session"), Value::Null])),
        ("createdAt", take("started")),
        (
            "distinctId",
            first([take("trace_person"), take("first_person")]),
        ),
        ("totalLatency", latency),
        ("inputTokens", take("input_tokens")),
        ("outputTokens", take("output_tokens")),
        ("inputCost", take("input_cost")),
        ("outputCost", take("output_cost")),
        ("requestCost", take("request_cost")),
        ("webSearchCost", take("search_cost")),
        ("totalCost", take("total_cost")),
        ("inputState", parsed(take("input_state"), room)),
        ("outputState", parsed(take("output_state"), room)),
        ("traceName", first([take("trace_name"), take("first_name")])),
        ("errorCount", take("errors")),
        ("isSupportTrace", is_support),
        ("tools", json!(tools)),
        ("events", events.into()),
    ] {
        if !value.is_null() {
            all.insert(name.into(), value);
        }
    }
    all.into()
}

fn one_event(mut row: BTreeMap<String, Value>, room: &mut Room) -> Value {
    let all = match row.remove("properties") {
        Some(all) => all,
        None => small_properties(&mut row, room),
    };
    let mut take = |name: &str| row.remove(name).unwrap_or_default();
    json!({"id": take("uuid"), "event": take("event"), "createdAt": take("timestamp"),
        "properties": properties(all, room)})
}

pub(crate) async fn run(
    engine: &Engine,
    target: &Target,
    node: &Value,
    request: &QueryRequest,
) -> Result<QueryResponse, ApiError> {
    let kind = node.get("kind").and_then(Value::as_str).unwrap_or_default();
    let node: Node = read("query", node)?;
    let reader = Reader {
        engine,
        target,
        request,
        node: &node,
    };
    let (from, to) = reader.range()?;
    let need = |id: &Option<String>, name: &str| {
        let id = id.clone().filter(|id| !id.is_empty());
        id.ok_or_else(|| ApiError::invalid("query", format!("The query needs a `{name}`.")))
    };
    let limit = node.limit.unwrap_or(100).clamp(1, MAX_TRACES);
    let offset = node.offset.unwrap_or(0);

    // 1. Which traces.
    let mut has_more = false;
    let mut until = to + AROUND;
    let ids: Vec<String> = if kind == "TraceQuery" {
        until = to + AFTER;
        vec![need(&node.trace_id, "traceId")?]
    } else {
        let mut values = json!({"from": reader.time(from - AROUND), "to": reader.time(until),
            "first": reader.time(from), "last": reader.time(to)});
        let mut more = String::new();
        if kind == "SessionQuery" {
            values["session"] = need(&node.session_id, "sessionId")?.into();
            more.push_str(" AND properties.$ai_session_id = {session}");
        }
        if let Some(person) = node.person_id.as_deref().filter(|id| !id.is_empty()) {
            let person: uuid::Uuid = person.parse().map_err(|_| {
                ApiError::invalid("query", "`personId` must be the uuid of a person.")
            })?;
            values["person"] = person.to_string().into();
            more.push_str(" AND toString(person_id) = {person}");
        }
        if let (Some(key), Some(index)) = (&node.group_key, node.group_type_index)
            && !key.is_empty()
        {
            if index > 4 {
                return Err(ApiError::invalid(
                    "query",
                    "`groupTypeIndex` must be 0 to 4.",
                ));
            }
            values["group"] = key.as_str().into();
            more.push_str(&format!(" AND $group_{index} = {{group}}"));
        }
        if node.filter_support_traces == Some(true) {
            more.push_str(" AND properties.ai_support_impersonated != 'true'");
        }
        let term = node.search_term.as_deref().unwrap_or_default().trim();
        if !term.is_empty() {
            values["term"] = pattern(term).into();
            more.push_str(&format!(
                " AND properties.$ai_trace_id IN (SELECT properties.$ai_trace_id FROM events \
                 WHERE {CALLS} AND timestamp >= {{from}} AND timestamp <= {{to}} \
                     AND (properties.$ai_input ILIKE {{term}} OR properties.$ai_output ILIKE {{term}} \
                         OR properties.$ai_output_choices ILIKE {{term}}))"
            ));
        }
        let order = match node.random_order {
            Some(true) => "rand()",
            _ => "min(timestamp) DESC, trace",
        };
        let sql = format!(
            "SELECT properties.$ai_trace_id AS trace FROM events \
             WHERE {EVENTS} AND timestamp >= {{from}} AND timestamp <= {{to}} \
                 AND properties.$ai_trace_id != '' AND properties.$ai_trace_id IS NOT NULL \
                 AND {{filters}}{more} \
             GROUP BY trace HAVING min(timestamp) <= {{last}} AND max(timestamp) >= {{first}} \
             ORDER BY {order} LIMIT {} OFFSET {offset}",
            limit + 1
        );
        let found = reader.rows(sql, values, true).await;
        let found = found.map_err(|error| match is_too_large(&error) && !term.is_empty() {
            true => {
                let text = "The prompts and answers of this time are too large to search. \
                    Choose a shorter time.";
                ApiError::invalid("query", text)
            }
            false => error,
        });
        let mut found = found?.rows;
        has_more = found.len() > limit as usize;
        found.truncate(limit as usize);
        let ids = found.iter().filter_map(|row| row.get("trace")?.as_str());
        ids.map(str::to_owned).collect()
    };
    let mut answer = QueryResponse {
        results: json!([]),
        columns: Some(vec![]),
        types: None,
        has_more,
        is_cached: false,
        calculated_at: Utc::now(),
        more: Map::from_iter([
            ("limit".into(), limit.into()),
            ("offset".into(), offset.into()),
        ]),
    };
    if ids.is_empty() {
        return Ok(answer);
    }

    // 2. What they cost, and what happened in them.
    let values = json!({"from": reader.time(from - AROUND), "to": reader.time(until), "ids": ids});
    let table = reader.rows(totals(), values.clone(), false).await?;
    let states = "SELECT properties.$ai_trace_id AS trace, \
            argMin(properties.$ai_input_state, timestamp) AS input_state, \
            argMin(properties.$ai_output_state, timestamp) AS output_state \
         FROM events WHERE event = '$ai_trace' AND timestamp >= {from} AND timestamp <= {to} \
             AND properties.$ai_trace_id IN {ids} GROUP BY trace LIMIT 1000";
    let states = reader.rows(states.into(), values.clone(), false).await;
    let states = match states {
        Err(error) if is_too_large(&error) => vec![],
        states => states?.rows,
    };
    let states = states.into_iter().filter_map(|mut row| {
        let trace = row.remove("trace")?.as_str()?.to_owned();
        Some((trace, row))
    });
    let mut states: HashMap<_, _> = states.collect();
    let (which, most) = match kind {
        // As in PostHog, lists have only what is directly below the trace.
        "TracesQuery" => (
            "(event IN ('$ai_metric', '$ai_feedback') \
                OR properties.$ai_parent_id = properties.$ai_trace_id)",
            MAX_EVENTS,
        ),
        _ => (
            "event != '$ai_trace'",
            node.events_limit
                .map_or(MAX_EVENTS, |limit| limit.saturating_add(1).min(MAX_EVENTS)),
        ),
    };
    let sql = |columns: &str| {
        format!(
            "SELECT properties.$ai_trace_id AS trace, uuid, event, timestamp, {columns} FROM events \
             WHERE {EVENTS} AND {which} AND timestamp >= {{from}} AND timestamp <= {{to}} \
                 AND properties.$ai_trace_id IN {{ids}} \
             ORDER BY timestamp, uuid LIMIT {most}"
        )
    };
    let found = reader.rows(sql("properties"), values.clone(), false).await;
    let found = match found {
        Err(error) if is_too_large(&error) => {
            reader.rows(sql(&small_columns()), values, false).await?
        }
        found => found?,
    };
    let mut room = Room::default();
    let mut events: HashMap<String, Vec<Value>> = HashMap::new();
    for row in found.rows {
        let trace = row.get("trace").and_then(Value::as_str).unwrap_or_default();
        events
            .entry(trace.to_owned())
            .or_default()
            .push(one_event(row, &mut room));
    }
    if let (Some(limit), "TraceQuery") = (node.events_limit, kind) {
        for list in events.values_mut() {
            answer.has_more |= list.len() > limit as usize;
            list.truncate(limit as usize);
        }
    }
    let mut rows = table.rows;
    if node.random_order == Some(true) {
        let place = |row: &BTreeMap<String, Value>| {
            let id = row.get("id").and_then(Value::as_str).unwrap_or_default();
            ids.iter().position(|other| other == id)
        };
        rows.sort_by_key(place);
    }
    let traces = rows.into_iter().map(|mut row| {
        let id = row.get("id").and_then(Value::as_str).unwrap_or_default();
        let events = events.remove(id).unwrap_or_default();
        row.extend(states.remove(id).unwrap_or_default());
        trace(row, events, &mut room)
    });
    answer.results = traces.collect();
    (answer.is_cached, answer.calculated_at) = (table.is_cached, table.at);
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_a_hundredth_is_rounded_as_in_clickhouse() {
        let of = |value: f64| latency(&[("trace_latency".to_owned(), json!(value))].into());
        assert_eq!(of(6.785), json!(6.78));
        assert_eq!(of(13.305), json!(13.3));
        assert_eq!(of(6.795), json!(6.8));
        assert_eq!(of(3.456), json!(3.46));
    }
}
