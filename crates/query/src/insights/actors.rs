//! `ActorsQuery`: the persons or groups behind a number of an insight.

use std::collections::HashMap;
use std::time::Duration;

use app_core::error::ApiError;
use app_core::query::QueryResponse;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{Insight, Made, bad, hogql, lifecycle, paths, read, retention, stickiness};
use crate::filters::{Scope, is_empty};
use crate::hogql::ast::{CompareOp, Expr, ExprKind, Query};
use crate::hogql::build::*;
use crate::hogql::{parse_expr, parse_order_by};

const MAX_ACTORS: u32 = 5_000;
/// Distinct ids of one person.
const MAX_IDS: i64 = 101;

/// What was clicked in the insight.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Selection {
    pub interval: Option<i64>,
    day: Value,
    pub series: Option<usize>,
    pub status: Option<String>,
    pub breakdown: Value,
    pub compare: Option<String>,
    pub operator: Option<String>,
    #[serde(rename = "includeRecordings")]
    include_recordings: Option<bool>,
}

impl Selection {
    pub fn day(&self) -> Option<String> {
        match &self.day {
            Value::Null => None,
            Value::String(text) => Some(text.clone()),
            other => Some(other.to_string()),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ActorsQuery {
    source: Value,
    select: Option<Vec<String>>,
    order_by: Option<Vec<String>>,
    search: Option<String>,
    properties: Value,
    fixed_properties: Value,
    limit: Option<u32>,
    offset: Option<u32>,
}

/// The query for the actors: a column `actor_id` and more. Second, the type of the group
/// if they are groups.
async fn source(insight: &Insight<'_>, node: &Value) -> Result<(Query, Option<u8>), ApiError> {
    let chosen: Selection = read(node)?;
    let source = &node["source"];
    match kind(source) {
        "RetentionQuery" => retention::actors(insight, source, &chosen).await,
        "LifecycleQuery" => lifecycle::actors(insight, source, &chosen).await,
        "StickinessQuery" => stickiness::actors(insight, source, &chosen).await,
        "PathsQuery" => Ok((
            paths::actors(insight, source, chosen.include_recordings == Some(true)).await?,
            None,
        )),
        kind => Err(bad(format!("The persons of a `{kind}` are not supported."))),
    }
}

/// `person` and `actor` are filled in later; until then they are the id.
fn column(text: &str) -> Result<Expr, ApiError> {
    let text = text.split("--").next().unwrap_or_default().trim();
    let mut expr = match text {
        "person" | "group" | "actor" | "id" | "person_display_name" => field(["actor_id"]),
        "person.$delete" => 1.into(),
        // Recordings are not matched to steps yet.
        "matched_recordings" => array([]),
        text => parse_expr(text).map_err(hogql)?,
    };
    let done = expr.visit_mut(&mut |expr| {
        if let ExprKind::Field(chain) = &mut expr.kind
            && let [name] = chain.as_mut_slice()
            && ["id", "person_id", "group_key"].contains(&name.as_str())
        {
            *name = "actor_id".to_owned();
        }
        Ok(())
    });
    done.map_err(hogql)?;
    Ok(expr)
}

fn kind(node: &Value) -> &str {
    node["kind"].as_str().unwrap_or_default()
}

/// Persons appear and disappear with new events, but pages should fit together.
const AGE: Duration = Duration::from_secs(60);

pub(super) async fn run(insight: &Insight<'_>, node: &Value) -> Result<QueryResponse, ApiError> {
    let age = insight.max_age.unwrap_or(AGE);
    if kind(node) != "ActorsQuery" {
        let (query, _) = source(insight, node).await?;
        let answer = insight.run(&query, age).await?;
        let made = Made::of(&answer);
        let table = answer.rows;
        let results = table.rows.into_iter().map(Value::Array).collect();
        return Ok(QueryResponse {
            columns: Some(table.columns),
            types: Some(table.types),
            ..made.response(results)
        });
    }
    let node: ActorsQuery = read(node)?;
    if node.source.is_null() {
        let message = "An `ActorsQuery` needs a source.";
        return Err(bad(message));
    }
    let (actors, group) = source(insight, &node.source).await?;
    let defaults = || match group {
        Some(_) => vec!["group".to_owned()],
        None => ["person", "id", "person.$delete"]
            .map(str::to_owned)
            .to_vec(),
    };
    let columns = node.select.filter(|columns| !columns.is_empty());
    let columns = columns.unwrap_or_else(defaults);
    let mut query = select(
        columns
            .iter()
            .map(|text| column(text))
            .collect::<Result<Vec<_>, _>>()?,
    )
    .from_query(actors, "source");

    let target = insight.target;
    let search = node
        .search
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let mut filters: Vec<Expr> = Vec::new();
    let (table, id) = match group {
        Some(_) => ("groups", "key"),
        None => ("persons", "id"),
    };
    let scope = if group.is_some() {
        Scope::Group
    } else {
        Scope::Person
    };
    for filter in [&node.properties, &node.fixed_properties] {
        if !is_empty(filter) {
            filters.push(target.filter(table, scope, filter).map_err(hogql)?);
        }
    }
    if let Some(text) = search {
        let contains = |value| {
            let value = call("toString", [value]);
            compare(CompareOp::ILike, value, format!("%{text}%"))
        };
        filters.push(match group {
            Some(_) => or([contains(property("name")), contains(field(["key"]))]),
            None => {
                let ids = select([field(["person_id"])])
                    .from("events")
                    .filter(contains(field(["distinct_id"])));
                or([
                    contains(property("email")),
                    contains(property("name")),
                    contains(field(["id"])),
                    compare(CompareOp::In, field(["id"]), ids.build()),
                ])
            }
        });
    }
    if !filters.is_empty() {
        let mut found = select([field([id])]).from(table);
        if let Some(group) = group {
            found = found.filter(eq(field(["index"]), i64::from(group)));
        }
        for filter in filters {
            found = found.filter(filter);
        }
        query = query.filter(compare(CompareOp::In, field(["actor_id"]), found.build()));
    }
    for text in node.order_by.iter().flatten() {
        let order = parse_order_by(text).map_err(hogql)?;
        let direction = if order.descending {
            Order::Desc
        } else {
            Order::Asc
        };
        // Written again as text, so that the names are treated as in `select`.
        query = query.order_by(column(&order.expr.to_string())?, direction);
    }
    // Pages must not overlap.
    query = query.order_by(field(["actor_id"]), Order::Asc);

    let limit = node.limit.unwrap_or(100).clamp(1, MAX_ACTORS);
    let offset = node.offset.unwrap_or(0);
    let query = query.limit(limit + 1).offset(offset).build();
    let answer = insight.run(&query, age).await?;
    let made = Made::of(&answer);
    let mut table = answer.rows;
    let has_more = table.rows.len() > limit as usize;
    table.rows.truncate(limit as usize);

    let names: Vec<&str> = columns
        .iter()
        .map(|text| text.split("--").next().unwrap_or_default().trim())
        .collect();
    let first = names
        .iter()
        .position(|name| ["person", "group", "actor", "person_display_name"].contains(name));
    let mut missing = None;
    if let Some(first) = first {
        let ids = table.rows.iter().filter_map(|row| row[first].as_str());
        let ids: Vec<String> = ids.map(str::to_owned).collect();
        let known = match group {
            Some(group) => groups(insight, group, &ids).await?,
            None => persons(insight, &ids).await?,
        };
        missing = Some(ids.len() - ids.iter().filter(|id| known.contains_key(*id)).count());
        for row in &mut table.rows {
            for (value, name) in row.iter_mut().zip(&names) {
                let id = value.as_str().unwrap_or_default().to_owned();
                match *name {
                    "person" | "group" | "actor" => {
                        *value = known.get(&id).cloned().unwrap_or_else(|| match group {
                            Some(group) => json!({"id": id, "group_type_index": group}),
                            None => json!({"id": id, "is_unresolved": true}),
                        });
                    }
                    "person_display_name" => {
                        let name = known.get(&id).map_or_else(|| id.clone(), display_name);
                        *value = json!({"display_name": name, "id": id});
                    }
                    _ => {}
                }
            }
        }
    }
    let extra = json!({"limit": limit, "offset": offset, "missing_actors_count": missing});
    let Value::Object(extra) = extra else {
        return Err(ApiError::internal("no object"));
    };
    let results = table.rows.into_iter().map(Value::Array).collect();
    Ok(QueryResponse {
        columns: Some(columns),
        types: Some(table.types),
        has_more,
        more: extra,
        ..made.response(results)
    })
}

fn display_name(actor: &Value) -> String {
    let properties = &actor["properties"];
    let names = ["email", "Email", "name", "Name", "username", "Username"];
    let found = names.iter().find_map(|name| {
        let name = properties[*name].as_str()?;
        (!name.is_empty()).then(|| name.to_owned())
    });
    let first_id = || actor["distinct_ids"][0].as_str().map(str::to_owned);
    let id = || actor["id"].as_str().unwrap_or_default().to_owned();
    found.or_else(first_id).unwrap_or_else(id)
}

fn parsed(value: &Value) -> Value {
    let parsed = value
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok());
    parsed.unwrap_or_else(|| Value::Object(Map::new()))
}

async fn persons(
    insight: &Insight<'_>,
    ids: &[String],
) -> Result<HashMap<String, Value>, ApiError> {
    let ids: Vec<uuid::Uuid> = ids.iter().filter_map(|id| id.parse().ok()).collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let columns = ["id", "properties", "is_identified", "created_at"];
    let query = select(columns.map(|name| field([name])))
        .from("persons")
        .filter(is_in(field(["id"]), ids.iter().map(|id| (*id).into())))
        .build();
    let rows = insight.run(&query, Duration::ZERO).await?.rows.rows;
    let mut distinct = insight
        .engine
        .distinct_ids(insight.target, &ids, MAX_IDS)
        .await?;
    let mut seen = last_seen(insight, &ids).await?;
    let persons = rows.into_iter().filter_map(|row| {
        let id = row[0].as_str()?.to_owned();
        let known = distinct.remove(&id).unwrap_or_default();
        let identified = row[2] == true || row[2] == 1;
        let person = json!({
            "id": id, "properties": parsed(&row[1]), "is_identified": identified,
            "created_at": row[3], "last_seen_at": seen.remove(row[0].as_str()?), "distinct_ids": known,
        });
        Some((id, person))
    });
    Ok(persons.collect())
}

async fn groups(
    insight: &Insight<'_>,
    group: u8,
    keys: &[String],
) -> Result<HashMap<String, Value>, ApiError> {
    if keys.is_empty() {
        return Ok(HashMap::new());
    }
    let query = select(["key", "properties", "created_at"].map(|name| field([name])))
        .from("groups")
        .filter(eq(field(["index"]), i64::from(group)))
        .filter(is_in(
            field(["key"]),
            keys.iter().map(|key| key.as_str().into()),
        ))
        .build();
    let rows = insight.run(&query, Duration::ZERO).await?.rows.rows;
    let groups = rows.into_iter().filter_map(|row| {
        let key = row[0].as_str()?.to_owned();
        let properties = parsed(&row[1]);
        let actor = json!({
            "id": key, "type": "group", "properties": properties, "group_key": key,
            "group_type_index": group, "created_at": row[2], "group_properties": properties,
        });
        Some((key, actor))
    });
    Ok(groups.collect())
}

/// The times of the last events. Most people were there in the last month, and it is
/// much faster to look at that first.
async fn last_seen(
    insight: &Insight<'_>,
    ids: &[uuid::Uuid],
) -> Result<HashMap<String, Value>, ApiError> {
    let recent = insight.target.clock.now - chrono::Duration::days(30);
    let mut open: Vec<uuid::Uuid> = ids.to_vec();
    let mut seen = HashMap::new();
    for op in [CompareOp::GtEq, CompareOp::Lt] {
        if open.is_empty() {
            break;
        }
        let query = select([
            field(["person_id"]).named("person"),
            call("max", [field(["timestamp"])]).named("last"),
        ])
        .from("events")
        .filter(compare(op, field(["timestamp"]), recent))
        .filter(is_in(
            field(["person_id"]),
            open.iter().map(|id| (*id).into()),
        ))
        .group_by([field(["person_id"])])
        .build();
        for row in insight.run(&query, AGE).await?.rows.rows {
            if let [Value::String(id), last] = row.as_slice() {
                open.retain(|other| other.to_string() != *id);
                seen.insert(id.clone(), last.clone());
            }
        }
    }
    Ok(seen)
}
