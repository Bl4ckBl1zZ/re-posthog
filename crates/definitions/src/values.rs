//! Values that were seen for a property, to pick from while typing.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::{Params, QueryOf};
use app_core::ids::TeamId;
use app_core::json::Room;
use app_core::query::{Freshness, QueryRequest};
use app_query::hogql::ast::{CompareOp, Expr};
use app_query::hogql::build::*;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};

use crate::names;

const TAG: &str = "definitions";
const VALUES: usize = 50;

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Which {
    /// The property.
    key: String,
    /// In the value.
    value: Option<String>,
    /// Only for events: values of these. As JSON, or with commas.
    #[serde(alias = "event_name")]
    event_names: Option<String>,
    /// Needed for groups.
    #[param(minimum = 0, maximum = 4)]
    group_type_index: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Found {
    #[schema(value_type = Object)]
    name: Value,
    /// How many events, persons or groups had it.
    count: i64,
}

/// At most 50, the most frequent first.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PropertyValues {
    results: Vec<Found>,
}

async fn find(
    context: &Context,
    team: TeamId,
    table: &str,
    which: &Which,
    condition: Vec<Expr>,
) -> Result<Json<PropertyValues>, ApiError> {
    if which.key.is_empty() {
        return Err(ApiError::invalid("key", "This field is required."));
    }
    let value = match which.key.as_str() {
        "distinct_id" if table == "events" => field(["distinct_id"]),
        key => property(key),
    };
    let mut query = select([value.clone().named("v"), call("count", []).named("n")])
        .from(table)
        .filter(and(condition))
        .filter(compare(CompareOp::NotEq, value.clone(), null()))
        .group_by([field(["v"])])
        .order_by(field(["n"]), Order::Desc)
        .order_by(field(["v"]), Order::Asc)
        .limit(VALUES as u32);
    if let Some(text) = which.value.as_deref().filter(|text| !text.is_empty()) {
        let text = text
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let value = call("toString", [value]);
        query = query.filter(compare(CompareOp::ILike, value, format!("%{text}%")));
    }
    let request = QueryRequest {
        query: json!({"kind": "HogQLQuery", "query": query.build().to_string()}),
        filters_override: None,
        variables_override: None,
        freshness: Freshness::CacheAllowed,
    };
    let answer = context.query.run(team, request).await?;
    let mut room = Room::default();
    let mut results: Vec<Found> = vec![];
    // By their JSON: a list can have very many different elements.
    let mut places: HashMap<String, usize> = HashMap::new();
    let mut add = |name: Value, count| match places.entry(name.to_string()) {
        Entry::Occupied(place) => results[*place.get()].count += count,
        Entry::Vacant(place) => {
            place.insert(results.len());
            results.push(Found { name, count });
        }
    };
    for row in answer.results.as_array().into_iter().flatten() {
        let count = row[1].as_i64().unwrap_or(0);
        // A list is filtered by its elements.
        let list = row[0].as_str().filter(|text| text.starts_with('['));
        let list = list.filter(|text| room.takes(text));
        match list.map(serde_json::from_str::<Vec<Value>>) {
            Some(Ok(items)) => items.into_iter().for_each(|item| add(item, count)),
            _ => add(row[0].clone(), count),
        }
    }
    results.sort_by_key(|found| -found.count);
    results.truncate(VALUES);
    Ok(Json(PropertyValues { results }))
}

/// Values of the last seven days.
#[utoipa::path(get, path = "/api/projects/{team_id}/events/values",
    operation_id = "listEventPropertyValues", tag = TAG,
    params(("team_id" = i64, Path), Which),
    responses((status = 200, body = PropertyValues), (status = 400, body = ErrorBody)))]
pub async fn events(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(which): QueryOf<Which>,
    headers: HeaderMap,
) -> Result<Json<PropertyValues>, ApiError> {
    let team = TeamId(team);
    let scope = Scope::read("query");
    context.auth.team(&headers, team, scope).await?;
    let days = |days| {
        let days = call("toIntervalDay", [Expr::from(days)]);
        call("minus", [call("now", []), days])
    };
    let time = || field(["timestamp"]);
    let mut all = vec![
        compare(CompareOp::GtEq, time(), days(7)),
        compare(CompareOp::LtEq, time(), days(-1)),
    ];
    let events = names(which.event_names.as_deref()).unwrap_or_default();
    if !events.is_empty() {
        let events = events.into_iter().map(Expr::from);
        all.push(is_in(field(["event"]), events));
    }
    find(&context, team, "events", &which, all).await
}

/// Current values of persons.
#[utoipa::path(get, path = "/api/projects/{team_id}/persons/values",
    operation_id = "listPersonPropertyValues", tag = TAG,
    params(("team_id" = i64, Path), Which),
    responses((status = 200, body = PropertyValues), (status = 400, body = ErrorBody)))]
pub async fn persons(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(which): QueryOf<Which>,
    headers: HeaderMap,
) -> Result<Json<PropertyValues>, ApiError> {
    let team = TeamId(team);
    let scope = Scope::read("person");
    context.auth.team(&headers, team, scope).await?;
    find(&context, team, "persons", &which, vec![]).await
}

/// Current values of the groups of one type.
#[utoipa::path(get, path = "/api/projects/{team_id}/groups/property_values",
    operation_id = "listGroupPropertyValues", tag = TAG,
    params(("team_id" = i64, Path), Which),
    responses((status = 200, body = PropertyValues), (status = 400, body = ErrorBody)))]
pub async fn groups(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(which): QueryOf<Which>,
    headers: HeaderMap,
) -> Result<Json<PropertyValues>, ApiError> {
    let team = TeamId(team);
    let scope = Scope::read("group");
    context.auth.team(&headers, team, scope).await?;
    let Some(index) = which.group_type_index else {
        return Err(ApiError::invalid(
            "group_type_index",
            "This field is required.",
        ));
    };
    let own = eq(field(["index"]), index);
    find(&context, team, "groups", &which, vec![own]).await
}
