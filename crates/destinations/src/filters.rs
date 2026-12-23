//! Which events a destination gets. The format is PostHog's: `events`, `actions`,
//! `properties` and `filter_test_accounts`.

use std::collections::{BTreeSet, HashMap, HashSet};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::json::Document;
use app_core::teams::Team;
use app_flags::matching::{PropertyFilter, Settings};
use chrono::Utc;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::events::Event;

/// Members among some persons, by cohort.
pub type Members = HashMap<i64, HashSet<Uuid>>;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Target {
    Event,
    Person,
    /// Columns of the event: its name and its distinct id.
    Metadata,
    /// `created_at` of the person.
    PersonMetadata,
}

#[derive(Debug, Clone)]
enum Node {
    All(Vec<Node>),
    Any(Vec<Node>),
    Property(Target, Box<PropertyFilter>),
    Cohort(i64, bool),
}

/// One of the events or steps of an action.
#[derive(Debug, Clone)]
struct Choice {
    /// `None`: every event.
    name: Option<String>,
    properties: Node,
}

#[derive(Debug, Clone)]
pub struct Filter {
    /// Empty: every event.
    choices: Vec<Choice>,
    properties: Node,
}

type Wrong = String;

fn list<'a>(value: &'a Value, key: &str) -> Result<&'a [Value], Wrong> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(format!("`{key}` must be a list.")),
    }
}

fn whole(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn node(filter: &Value, depth: usize) -> Result<Node, Wrong> {
    if depth > 10 {
        return Err("The filters are nested too deeply.".into());
    }
    let nodes = |items: &[Value]| {
        let items = items.iter().map(|item| node(item, depth + 1));
        items.collect::<Result<Vec<_>, _>>()
    };
    let map = match filter {
        Value::Null => return Ok(Node::All(vec![])),
        Value::Array(items) => return Ok(Node::All(nodes(items)?)),
        Value::Object(map) => map,
        _ => return Err("A filter must be an object.".into()),
    };
    if let Some(Value::Array(items)) = map.get("values") {
        let kind = map.get("type").and_then(Value::as_str).unwrap_or("AND");
        let nodes = nodes(items)?;
        return Ok(match kind.eq_ignore_ascii_case("or") && !nodes.is_empty() {
            true => Node::Any(nodes),
            false => Node::All(nodes),
        });
    }
    if map.is_empty() {
        return Ok(Node::All(vec![]));
    }
    property(map)
}

fn property(map: &Map<String, Value>) -> Result<Node, Wrong> {
    let word = |key: &str| map.get(key).and_then(Value::as_str);
    let key = word("key").unwrap_or_default();
    let kind = word("type").unwrap_or("event");
    let target = match kind {
        "event" | "feature" => Target::Event,
        "person" => Target::Person,
        "event_metadata" if ["event", "distinct_id"].contains(&key) => Target::Metadata,
        "person_metadata" if key == "created_at" => Target::PersonMetadata,
        "cohort" | "static-cohort" | "dynamic-cohort" | "precalculated-cohort" => {
            let id = map.get("value").and_then(whole);
            let id = id.ok_or("The value of a cohort filter must be the id of a cohort.")?;
            let is_negated = map
                .get("negation")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || word("operator") == Some("not_in");
            return Ok(Node::Cohort(id, is_negated));
        }
        other => {
            return Err(format!(
                "Filters of type `{other}` do not work here. Use properties of events or persons, \
                 or cohorts."
            ));
        }
    };
    if key.is_empty() {
        return Err("A property filter has no key.".into());
    }
    // The matching of flags knows only persons.
    let mut map = map.clone();
    map.insert("type".into(), "person".into());
    map.remove("group_type_index");
    let filter: PropertyFilter = serde_json::from_value(map.into())
        .map_err(|_| format!("The filter on `{key}` has an operator that does not work here."))?;
    if let Err(error) = filter.matches(&json_object(key), &settings()) {
        // Such as a range without its end. The value of the test is text, for which
        // comparisons of numbers fail too.
        let error = error.to_string();
        if !error.starts_with("value is not") {
            return Err(format!("The filter on `{key}` does not work: {error}."));
        }
    }
    Ok(Node::Property(target, Box::new(filter)))
}

fn json_object(key: &str) -> Map<String, Value> {
    Map::from_iter([(key.to_owned(), Value::from("0"))])
}

fn settings() -> Settings {
    Settings {
        timezone: chrono_tz::UTC,
        now: Utc::now(),
        explicit_exact: true,
        null_counts_as_not_set: true,
    }
}

/// One step of an action, for which all must hold.
fn step(step: &Value) -> Result<Choice, Wrong> {
    let word = |key: &str| {
        let text = step.get(key).and_then(Value::as_str);
        text.filter(|text| !text.is_empty())
    };
    for key in ["selector", "tag_name", "text", "href"] {
        if word(key).is_some() {
            return Err("Actions that look for an element of the page do not work here.".into());
        }
    }
    let mut all = vec![node(step.get("properties").unwrap_or(&Value::Null), 0)?];
    if let Some(url) = word("url") {
        let operator = match word("url_matching") {
            Some("exact") => "exact",
            Some("regex") => "regex",
            _ => "icontains",
        };
        let url = json!({"key": "$current_url", "type": "event", "value": url,
            "operator": operator});
        all.push(node(&url, 0)?);
    }
    Ok(Choice {
        name: word("event").map(str::to_owned),
        properties: Node::All(all),
    })
}

impl Filter {
    /// `actions` has the steps of the actions of the project, by id.
    pub fn parse(
        filters: &Value,
        actions: &HashMap<i64, Value>,
        test_accounts: &Value,
    ) -> Result<Self, Wrong> {
        if !filters.is_object() && !filters.is_null() {
            return Err("The filters must be an object.".into());
        }
        let mut choices = vec![];
        for event in list(filters, "events")? {
            let name = match event.get("id") {
                None | Some(Value::Null) => None,
                Some(Value::String(name)) => Some(name.clone()),
                Some(_) => return Err("The id of an event must be its name.".into()),
            };
            choices.push(Choice {
                name,
                properties: node(event.get("properties").unwrap_or(&Value::Null), 0)?,
            });
        }
        for action in list(filters, "actions")? {
            let id = action.get("id").and_then(whole);
            let steps = id.and_then(|id| actions.get(&id));
            let steps = steps.ok_or("One of the actions does not exist.")?;
            let steps = steps.as_array().map(Vec::as_slice).unwrap_or_default();
            if steps.is_empty() {
                return Err("One of the actions has no steps.".into());
            }
            for item in steps {
                choices.push(step(item)?);
            }
        }
        let mut all = vec![node(filters.get("properties").unwrap_or(&Value::Null), 0)?];
        let without_tests = filters.get("filter_test_accounts").and_then(Value::as_bool);
        if without_tests == Some(true) {
            all.push(node(test_accounts, 0)?);
        }
        Ok(Self {
            choices,
            properties: Node::All(all),
        })
    }

    /// `None`: all.
    pub fn names(&self) -> Option<BTreeSet<String>> {
        if self.choices.is_empty() {
            return None;
        }
        self.choices
            .iter()
            .map(|choice| choice.name.clone())
            .collect()
    }

    pub fn cohorts(&self) -> HashSet<i64> {
        let mut found = HashSet::new();
        self.properties.cohorts(&mut found);
        for choice in &self.choices {
            choice.properties.cohorts(&mut found);
        }
        found
    }

    /// Whether an event with this name can match.
    pub fn wants(&self, name: &str) -> bool {
        let fits = |choice: &Choice| choice.name.as_deref().is_none_or(|wanted| wanted == name);
        self.choices.is_empty() || self.choices.iter().any(fits)
    }

    /// Whether somebody chose this event itself, and not just all events.
    pub fn is_named(&self, name: &str) -> bool {
        let mut choices = self.choices.iter();
        choices.any(|choice| choice.name.as_deref() == Some(name))
    }

    pub fn matches(&self, event: &Event, members: &Members) -> bool {
        let settings = settings();
        let fits = |choice: &Choice| {
            choice.name.as_ref().is_none_or(|name| *name == event.event)
                && choice.properties.matches(event, members, &settings)
        };
        (self.choices.is_empty() || self.choices.iter().any(fits))
            && self.properties.matches(event, members, &settings)
    }
}

impl Node {
    fn cohorts(&self, found: &mut HashSet<i64>) {
        match self {
            Self::All(nodes) | Self::Any(nodes) => {
                nodes.iter().for_each(|node| node.cohorts(found));
            }
            Self::Cohort(id, _) => {
                found.insert(*id);
            }
            Self::Property(..) => {}
        }
    }

    fn matches(&self, event: &Event, members: &Members, settings: &Settings) -> bool {
        match self {
            Self::All(nodes) => nodes.iter().all(|it| it.matches(event, members, settings)),
            Self::Any(nodes) => nodes.iter().any(|it| it.matches(event, members, settings)),
            Self::Cohort(id, negated) => {
                let is_member = members
                    .get(id)
                    .is_some_and(|members| members.contains(&event.person_id));
                is_member != *negated
            }
            Self::Property(target, filter) => {
                let one = |value: Value| Map::from_iter([(filter.key.clone(), value)]);
                let found = match target {
                    Target::Event => filter.matches(&event.properties, settings),
                    Target::Person if filter.key == "distinct_id" => {
                        filter.matches(&one(event.distinct_id.clone().into()), settings)
                    }
                    Target::Person => filter.matches(&event.person_properties, settings),
                    Target::Metadata => {
                        let value = match filter.key.as_str() {
                            "event" => &event.event,
                            _ => &event.distinct_id,
                        };
                        filter.matches(&one(value.clone().into()), settings)
                    }
                    Target::PersonMetadata => {
                        let created = crate::events::iso(event.person_created_at);
                        filter.matches(&one(created.into()), settings)
                    }
                };
                found.unwrap_or(false)
            }
        }
    }
}

/// Reads the actions that the filters name, and checks them for one team.
pub async fn for_team(
    context: &Context,
    team: &Team,
    filters: &Value,
) -> Result<Filter, FilterError> {
    let named = list(filters, "actions").unwrap_or_default();
    let ids: Vec<i64> = named.iter().filter_map(|it| whole(it.get("id")?)).collect();
    let mut actions = HashMap::new();
    if !ids.is_empty() {
        let rows: Vec<(i64, Document)> = sqlx::query_as(
            "SELECT id, steps FROM actions
             WHERE project_id = $1 AND id = ANY($2) AND deleted_at IS NULL",
        )
        .bind(team.project_id)
        .bind(ids)
        .fetch_all(&context.postgres)
        .await
        .map_err(|error| FilterError::Database(error.into()))?;
        actions.extend(rows.into_iter().map(|(id, steps)| (id, steps.value)));
    }
    let filter = Filter::parse(filters, &actions, &team.test_account_filters);
    let filter = filter.map_err(FilterError::Wrong)?;
    let cohorts: Vec<i64> = filter.cohorts().into_iter().collect();
    if !cohorts.is_empty() {
        let known: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM cohorts
             WHERE project_id = $1 AND id = ANY($2) AND deleted_at IS NULL",
        )
        .bind(team.project_id)
        .bind(&cohorts)
        .fetch_one(&context.postgres)
        .await
        .map_err(|error| FilterError::Database(error.into()))?;
        if known != cohorts.len() as i64 {
            return Err(FilterError::Wrong(
                "One of the cohorts does not exist.".into(),
            ));
        }
    }
    Ok(filter)
}

#[derive(Debug)]
pub enum FilterError {
    /// What the person who wrote the filters can change.
    Wrong(String),
    Database(ApiError),
}

/// Which of these persons are in the cohorts now.
pub async fn members(
    context: &Context,
    team: TeamId,
    cohorts: &HashSet<i64>,
    persons: &HashSet<Uuid>,
) -> Result<Members, ApiError> {
    let mut found = Members::new();
    if cohorts.is_empty() || persons.is_empty() {
        return Ok(found);
    }
    let persons: Vec<Uuid> = persons.iter().copied().collect();
    let ids: Vec<i64> = cohorts.iter().copied().collect();
    let known: Vec<(i64, bool, Option<i64>)> = sqlx::query_as(
        "SELECT c.id, c.is_static, k.version FROM cohorts c
         LEFT JOIN cohort_calculations k ON k.cohort_id = c.id AND k.team_id = $2
         WHERE c.id = ANY($1)",
    )
    .bind(&ids)
    .bind(team)
    .fetch_all(&context.postgres)
    .await?;
    for (id, is_static, version) in known {
        let of_cohort = found.entry(id).or_default();
        if is_static {
            let members: Vec<Uuid> = sqlx::query_scalar(
                "SELECT person_uuid FROM static_cohort_members
                 WHERE cohort_id = $1 AND team_id = $2 AND person_uuid = ANY($3)",
            )
            .bind(id)
            .bind(team)
            .bind(&persons)
            .fetch_all(&context.postgres)
            .await?;
            of_cohort.extend(members);
            continue;
        }
        let Some(version) = version else { continue };
        for persons in persons.chunks(1000) {
            #[derive(serde::Deserialize)]
            struct Member {
                person_id: Uuid,
            }
            let statement = context
                .clickhouse_read
                .statement(
                    "SELECT DISTINCT person_id FROM cohort_members WHERE team_id = {team:Int64} \
                     AND cohort_id = {cohort:Int64} AND version = {version:UInt64} \
                     AND person_id IN {persons:Array(UUID)}",
                )
                .param("team", team)
                .param("cohort", id)
                .param("version", version)
                .param_array("persons", persons.iter().map(Uuid::to_string));
            let rows = statement.rows::<Member>().await.map_err(unavailable)?;
            of_cohort.extend(rows.into_iter().map(|row| row.person_id));
        }
    }
    Ok(found)
}

pub fn unavailable(error: app_core::clickhouse::Error) -> ApiError {
    match error.is_temporary() {
        true => ApiError::Unavailable("ClickHouse does not answer now.".into()),
        false => ApiError::internal(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::example;

    fn check(filters: Value, event: &Event) -> Result<bool, Wrong> {
        let actions = HashMap::from([
            (
                7,
                json!([{"event": "paid", "properties": [
                {"key": "total", "type": "event", "operator": "gt", "value": 10}]}, {"event": "refunded"}]),
            ),
            (8, json!([{"event": "$autocapture", "selector": "button"}])),
            (9, json!([{"event": "$pageview", "url": "pricing"}])),
        ]);
        let tests = json!([{"key": "email", "type": "person", "operator": "not_icontains",
            "value": "@example.com"}]);
        let filter = Filter::parse(&filters, &actions, &tests)?;
        let members = HashMap::from([(3, HashSet::from([event.person_id]))]);
        let found = filter.matches(event, &members);
        assert!(
            !found || filter.wants(&event.event),
            "wants() must not miss it"
        );
        Ok(found)
    }

    #[test]
    fn events_and_properties() {
        let view = example(None);
        let mut paid = example(Some("paid"));
        paid.properties.insert("total".into(), json!(11));
        let property = |key: &str, kind: &str, operator: &str, value: Value| json!({"key": key, "type": kind, "operator": operator, "value": value});
        for (filters, on_view, on_paid) in [
            (json!({}), true, true),
            (
                json!({"events": [{"id": "paid", "type": "events"}]}),
                false,
                true,
            ),
            (json!({"events": [{"id": null}]}), true, true),
            (
                json!({"events": [{"id": "paid"}, {"id": "$pageview", "properties": [
                property("$browser", "event", "exact", json!(["Chrome"]))]}]}),
                false,
                true,
            ),
            (
                json!({"properties": [property("$browser", "event", "exact", json!(["Firefox"]))]}),
                true,
                true,
            ),
            (
                json!({"properties": [property("total", "event", "is_set", Value::Null)]}),
                false,
                true,
            ),
            (
                json!({"properties": [property("total", "event", "gte", json!("11"))]}),
                false,
                true,
            ),
            (
                json!({"properties": [property("email", "person", "regex", json!("^ann@"))]}),
                true,
                true,
            ),
            (
                json!({"properties": [property("event", "event_metadata", "is_not", json!("paid"))]}),
                true,
                false,
            ),
            (
                json!({"properties": {"type": "OR", "values": [
                {"type": "AND", "values": [property("total", "event", "gt", json!(100))]},
                {"type": "AND", "values": [property("$lib", "event", "exact", json!("web"))]}]}}),
                true,
                true,
            ),
            (
                json!({"properties": [{"key": "id", "type": "cohort", "value": 3}]}),
                true,
                true,
            ),
            (
                json!({"properties": [{"key": "id", "type": "cohort", "value": 3, "operator": "not_in"}]}),
                false,
                false,
            ),
            (
                json!({"properties": [{"key": "id", "type": "cohort", "value": 4}]}),
                false,
                false,
            ),
            (json!({"actions": [{"id": 7}]}), false, true),
            (json!({"actions": [{"id": "9"}]}), true, false),
            (json!({"filter_test_accounts": true}), false, false),
        ] {
            assert_eq!(check(filters.clone(), &view), Ok(on_view), "{filters}");
            assert_eq!(check(filters.clone(), &paid), Ok(on_paid), "{filters}");
        }
    }

    #[test]
    fn what_does_not_work_is_refused() {
        for filters in [
            json!([]),
            json!({"events": {}}),
            json!({"events": [{"id": 1}]}),
            json!({"actions": [{"id": 1}]}),
            json!({"actions": [{"id": 8}]}),
            json!({"properties": [{"key": "a = 1", "type": "hogql"}]}),
            json!({"properties": [{"key": "a", "type": "event", "operator": "sounds_like", "value": 1}]}),
            json!({"properties": [{"key": "a", "type": "event", "operator": "between", "value": 1}]}),
        ] {
            assert!(check(filters.clone(), &example(None)).is_err(), "{filters}");
        }
    }
}
