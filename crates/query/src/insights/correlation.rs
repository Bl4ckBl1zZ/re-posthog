//! `FunnelCorrelationQuery`: which events, and which properties of a person or group, go
//! with coming through a funnel or with getting lost in it.
//!
//! The funnel says who entered, when, and who came to the last step. An event counts for
//! someone if they did it between their first and last step, or, if they got lost, before
//! their time for the funnel was over.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash as _, Hasher as _};

use app_core::error::ApiError;
use app_core::query::QueryResponse;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::actors::{Actors, Who};
use super::funnels::{Entrant, FunnelsQuery, known_actor};
use super::nodes::Node;
use super::range::Range;
use super::{Insight, Made, bad, hogql, read, resolved};
use crate::execute::RunError;
use crate::hogql::Error;
use crate::hogql::ast::{CompareOp, Expr, Query};
use crate::hogql::build::*;

/// Properties in one question.
const MAX_PROPERTIES: usize = 20;
/// Names of events that can be told apart.
const MAX_EVENTS: usize = 50_000;
/// A property with more values than this, such as a mail address, says nothing about others.
const MAX_VALUES: usize = 20_000;
/// Bytes of the different values of a property: each can be as long as a person allows.
const MAX_TEXT: usize = 4 << 20;
/// The strongest ones on each side.
const SHOWN: usize = 50;
/// Fewer people than this, or than this share, are an accident.
const LEAST: f64 = 25.0;
const LEAST_SHARE: f64 = 0.02;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    #[default]
    Events,
    Properties,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Correlation {
    source: Value,
    #[serde(rename = "funnelCorrelationType")]
    what: What,
    /// The properties to look at.
    #[serde(rename = "funnelCorrelationNames")]
    names: Option<Vec<String>>,
    #[serde(rename = "funnelCorrelationExcludeNames")]
    without: Option<Vec<String>>,
    #[serde(rename = "funnelCorrelationExcludeEventNames")]
    without_events: Option<Vec<String>>,
}

/// `FunnelCorrelationActorsQuery`: the people behind one number.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Chosen {
    #[serde(rename = "funnelCorrelationPersonConverted")]
    converted: Option<bool>,
    #[serde(rename = "funnelCorrelationPersonEntity")]
    event: Option<Node>,
    #[serde(rename = "funnelCorrelationPropertyValues")]
    values: Option<Vec<PropertyValue>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct PropertyValue {
    key: String,
    /// Empty for people without the property.
    value: Value,
}

/// Of those who came through, and of those who got lost.
type Counts = (u64, u64);
/// An id is shorter this way. Two different ones are never the same in practice.
pub(super) type Key = (u64, u64);
type Entrants = HashMap<Key, Entrant>;

pub(super) fn key(id: &str) -> Key {
    let hash = |seed: u8| {
        let mut hash = DefaultHasher::new();
        (seed, id).hash(&mut hash);
        hash.finish()
    };
    (hash(0), hash(1))
}

fn add(counts: &mut Counts, is_done: bool) {
    match is_done {
        true => counts.0 += 1,
        false => counts.1 += 1,
    }
}

fn line<'a, T: Deserialize<'a>>(line: &'a [u8]) -> Result<T, RunError> {
    serde_json::from_slice(line)
        .map_err(|error| RunError::Other(app_core::clickhouse::Error::Result(error)))
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ByEvent(HashMap<String, Counts>);

/// For each property its values. `None` if there are too many.
#[derive(Debug, Default, Serialize, Deserialize)]
struct ByValue(Vec<Option<Values>>);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Values {
    bytes: usize,
    all: HashMap<String, Counts>,
}

#[derive(Debug, Clone, PartialEq)]
struct Found {
    /// The event or the property.
    name: String,
    value: Option<String>,
    counts: Counts,
    odds: f64,
}

/// How much more often it comes with success than without. One is added everywhere, so
/// that nothing is divided by zero and few people are no strong sign.
fn odds((done, lost): Counts, (all_done, all_lost): Counts) -> f64 {
    let one = |number: u64| number as f64 + 1.0;
    one(done) * one(all_lost.saturating_sub(lost))
        / (one(all_done.saturating_sub(done)) * one(lost))
}

/// The strongest first, and those that say nothing not at all.
fn ranked(
    found: impl IntoIterator<Item = (String, Option<String>, Counts)>,
    all: Counts,
) -> Vec<Found> {
    let least = LEAST.min(LEAST_SHARE * (all.0 + all.1) as f64);
    let mut list: Vec<Found> = found
        .into_iter()
        .filter(|(_, _, counts)| (counts.0 + counts.1) as f64 >= least)
        .map(|(name, value, counts)| Found {
            odds: odds(counts, all),
            name,
            value,
            counts,
        })
        .filter(|found| found.odds != 1.0)
        .collect();
    list.sort_by(|a, b| {
        let strength = |found: &Found| found.odds.ln().abs();
        let people = |found: &Found| found.counts.0 + found.counts.1;
        strength(b)
            .total_cmp(&strength(a))
            .then_with(|| people(b).cmp(&people(a)))
            .then_with(|| (&a.name, &a.value).cmp(&(&b.name, &b.value)))
    });
    let mut shown = [0; 2];
    list.retain(|found| {
        let shown = &mut shown[usize::from(found.odds > 1.0)];
        *shown += 1;
        *shown <= SHOWN
    });
    list
}

/// The funnel inside, with or without a node for its people around it.
fn funnel_of(node: &Value) -> Result<FunnelsQuery, ApiError> {
    let mut source = &node["source"];
    if source["kind"] == "FunnelsActorsQuery" {
        source = &source["source"];
    }
    if source["kind"] != "FunnelsQuery" {
        return Err(bad("A correlation needs a funnel as its `source`."));
    }
    read(source)
}

/// Which events are steps: they go with success by themselves.
fn step_names(nodes: &[Node], names: &mut BTreeSet<String>) {
    for node in nodes {
        match node.kind.as_str() {
            "EventsNode" => names.extend(node.event.clone()),
            _ => step_names(&node.nodes, names),
        }
    }
}

fn step_actions<'a>(nodes: &'a [Node], actions: &mut Vec<&'a Node>) {
    for node in nodes {
        match node.kind.as_str() {
            "ActionsNode" => actions.push(node),
            _ => step_actions(&node.nodes, actions),
        }
    }
}

fn fingerprint(entrants: &Entrants) -> String {
    let mut sorted: Vec<_> = entrants.iter().collect();
    sorted.sort_unstable_by_key(|(key, _)| **key);
    let mut hash = DefaultHasher::new();
    sorted.hash(&mut hash);
    format!("{} {:x}", entrants.len(), hash.finish())
}

/// Text of a property of the row, empty without one.
fn text(name: &str) -> Expr {
    call("ifNull", [call("toString", [property(name)]), "".into()])
}

impl Insight<'_> {
    pub async fn correlation(&self, node: &Value) -> Result<QueryResponse, ApiError> {
        let query: Correlation = read(node)?;
        let funnel = funnel_of(node)?;
        let names = query.properties()?;
        let (entered, range, made) = self.funnel_entrants(&funnel, false).await?;
        let entrants: Entrants = entered.keys.into_iter().zip(entered.who).collect();
        let mut all = (0, 0);
        for one in entrants.values() {
            add(&mut all, one.is_done);
        }
        let mut too_many = vec![];
        let (found, more) = match query.what {
            // Without both sides there is nothing to compare.
            _ if all.0 == 0 || all.1 == 0 => (vec![], made),
            What::Events => {
                let without = query.without_events.as_deref().unwrap_or(&[]);
                let (events, made) = self.by_event(&funnel, &range, entrants).await?;
                let events = events.0.into_iter();
                let events = events.filter(|(name, _)| !without.contains(name));
                let events = events.map(|(name, counts)| (name, None, counts));
                (ranked(events, all), made)
            }
            What::Properties => {
                let who = self.funnel_who(&funnel);
                let (values, made) = self.by_value(who, &names, &range, entrants).await?;
                let mut found = vec![];
                for (name, values) in names.iter().zip(values.0) {
                    let Some(values) = values else {
                        too_many.push(name.clone());
                        continue;
                    };
                    let known = values.all.values();
                    let known = known.fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1));
                    let missing = (all.0 - known.0, all.1 - known.1);
                    if missing != (0, 0) {
                        found.push((name.clone(), Some(String::new()), missing));
                    }
                    let values = values.all.into_iter();
                    found.extend(values.map(|(value, own)| (name.clone(), Some(value), own)));
                }
                (ranked(found, all), made)
            }
        };
        let events: Vec<Value> = found
            .into_iter()
            .map(|one| {
                let mut row = json!({
                    "name": one.name,
                    "success_count": one.counts.0,
                    "failure_count": one.counts.1,
                    "odds_ratio": one.odds,
                    "correlation_type": if one.odds > 1.0 { "success" } else { "failure" },
                });
                if let Some(value) = one.value {
                    row["value"] = value.into();
                }
                row
            })
            .collect();
        let (few, many) = (all.0.min(all.1), all.0.max(all.1));
        let results = json!({
            "events": events,
            "success_total": all.0,
            "failure_total": all.1,
            // With so few on one side, the numbers say little.
            "skewed": many > 10 * few,
            "too_many_values": too_many,
        });
        let mut response = Made::all([made, more]).response(results);
        let range = resolved(&range);
        response.more.insert("resolved_date_range".into(), range);
        Ok(response)
    }

    /// The people behind one number, sorted by their id.
    pub(super) async fn correlation_actors(&self, node: &Value) -> Result<Actors, ApiError> {
        let chosen: Chosen = read(node)?;
        let funnel = funnel_of(&node["source"])?;
        let who = self.funnel_who(&funnel);
        let is_done = chosen.converted.unwrap_or(true);
        let value = chosen.values.iter().flatten().next().cloned();
        let event = chosen.event.and_then(|node| node.event);
        // Who has no such property is found by leaving out who has it.
        let wants_ids = value
            .as_ref()
            .is_some_and(|one| wanted(&one.value).is_empty());
        let (entered, range, _) = self.funnel_entrants(&funnel, wants_ids).await?;
        let ids = entered.ids;
        let mut entrants: Entrants = entered.keys.into_iter().zip(entered.who).collect();
        entrants.retain(|_, one| one.is_done == is_done);
        let ids = match (event, value) {
            (Some(event), None) => self.who_did(&funnel, &range, &event, entrants).await?,
            (None, Some(one)) if wants_ids => {
                let known = self.who_has(who, &one.key, None, &range, &entrants).await?;
                let known: HashSet<Key> = known.iter().map(|id| key(id)).collect();
                let is_wanted =
                    |id: &String| entrants.contains_key(&key(id)) && !known.contains(&key(id));
                ids.into_iter().filter(is_wanted).collect()
            }
            (None, Some(one)) => {
                let value = wanted(&one.value);
                self.who_has(who, &one.key, Some(&value), &range, &entrants)
                    .await?
            }
            _ => return Err(bad("Choose one event, or one value of a property.")),
        };
        let ids: BTreeSet<String> = ids.into_iter().collect();
        Ok(Actors::List(ids.into_iter().collect(), who))
    }

    /// One row for each actor: the times and names of what they did besides the steps.
    fn other_events(
        &self,
        funnel: &FunnelsQuery,
        range: &Range,
        only: Option<&str>,
    ) -> Result<Query, Error> {
        let time = || field(["timestamp"]);
        let actor = self.funnel_actor(funnel)?;
        let mut all = range.conditions(&time());
        all.extend(known_actor(&actor));
        let mut names = BTreeSet::new();
        step_names(&funnel.series, &mut names);
        if let Some(only) = only {
            all.push(eq(field(["event"]), only));
        }
        if !names.is_empty() {
            let names = tuple(names.iter().map(|name| name.as_str().into()));
            all.push(compare(CompareOp::NotIn, field(["event"]), names));
        }
        let mut actions = vec![];
        step_actions(&funnel.series, &mut actions);
        for action in actions {
            if let Some(which) = action.which(self.target)? {
                all.push(not(call("ifNull", [which, false.into()])));
            }
        }
        let list = |of: Expr| call("groupArray", [of]);
        Ok(select([
            call("toString", [actor.clone()]).named("actor"),
            list(call("toUnixTimestamp64Micro", [time()])).named("times"),
            list(field(["event"])).named("names"),
        ])
        .from("events")
        .filter(and(all))
        .group_by([actor])
        .build())
    }

    async fn by_event(
        &self,
        funnel: &FunnelsQuery,
        range: &Range,
        entrants: Entrants,
    ) -> Result<(ByEvent, Made), ApiError> {
        let query = self.other_events(funnel, range, None).map_err(hogql)?;
        let rules = format!("correlation {}", fingerprint(&entrants));
        let each = move |all: &mut ByEvent, row: &[u8]| {
            let (actor, times, names): (String, Vec<i64>, Vec<String>) = line(row)?;
            let Some(one) = entrants.get(&key(&actor)) else {
                return Ok(());
            };
            let own = times
                .iter()
                .zip(&names)
                .filter(|(time, _)| one.covers(**time));
            let own: HashSet<&str> = own.map(|(_, name)| name.as_str()).collect();
            for name in own {
                let is_full = all.0.len() >= MAX_EVENTS;
                match all.0.get_mut(name) {
                    Some(counts) => add(counts, one.is_done),
                    None if is_full => {
                        return Err(RunError::Limit("There are too many different events."));
                    }
                    None => add(all.0.entry(name.to_owned()).or_default(), one.is_done),
                }
            }
            Ok(())
        };
        self.fold(&query, self.age(range), rules, each).await
    }

    async fn who_did(
        &self,
        funnel: &FunnelsQuery,
        range: &Range,
        event: &str,
        entrants: Entrants,
    ) -> Result<Vec<String>, ApiError> {
        let query = self.other_events(funnel, range, Some(event));
        let query = query.map_err(hogql)?;
        let rules = format!("correlation actors {}", fingerprint(&entrants));
        let each = move |all: &mut Vec<String>, row: &[u8]| {
            let (actor, times, _): (String, Vec<i64>, Vec<String>) = line(row)?;
            let one = entrants.get(&key(&actor));
            if one.is_some_and(|one| times.iter().any(|time| one.covers(*time))) {
                all.push(actor);
            }
            Ok(())
        };
        Ok(self.fold(&query, self.age(range), rules, each).await?.0)
    }

    /// One row for each person or group: the id and the texts of these properties.
    fn values(&self, who: Who, names: &[String], only: Vec<Expr>) -> Result<Query, ApiError> {
        let (table, id) = match who {
            Who::Person => ("persons", "id"),
            Who::Group(_) => ("groups", "key"),
            _ => {
                return Err(bad(
                    "Only persons and groups have properties, and this funnel counts something else.",
                ));
            }
        };
        let mut query = select([
            call("toString", [field([id])]).named("actor"),
            array(names.iter().map(|name| text(name))).named("texts"),
        ])
        .from(table);
        if let Who::Group(index) = who {
            query = query.filter(eq(field(["index"]), i64::from(index)));
        }
        Ok(only
            .into_iter()
            .fold(query, |query, one| query.filter(one))
            .build())
    }

    async fn by_value(
        &self,
        who: Who,
        names: &[String],
        range: &Range,
        entrants: Entrants,
    ) -> Result<(ByValue, Made), ApiError> {
        let query = self.values(who, names, vec![])?;
        let rules = format!("correlation {}", fingerprint(&entrants));
        let each = move |all: &mut ByValue, row: &[u8]| {
            let (actor, texts): (String, Vec<String>) = line(row)?;
            if all.0.is_empty() {
                all.0 = vec![Some(Values::default()); texts.len()];
            }
            let Some(one) = entrants.get(&key(&actor)) else {
                return Ok(());
            };
            for (place, text) in all.0.iter_mut().zip(texts) {
                if text.is_empty() {
                    continue;
                }
                if let Some(values) = place {
                    if !values.all.contains_key(&text) {
                        values.bytes += text.len();
                    }
                    add(values.all.entry(text).or_default(), one.is_done);
                    if values.all.len() > MAX_VALUES || values.bytes > MAX_TEXT {
                        *place = None;
                    }
                }
            }
            Ok(())
        };
        let (mut all, made) = self
            .fold::<ByValue>(&query, self.age(range), rules, each)
            .await?;
        // Without any person in the table.
        all.0.resize_with(names.len(), || Some(Values::default()));
        Ok((all, made))
    }

    /// Those with this value, or with any.
    async fn who_has(
        &self,
        who: Who,
        name: &str,
        value: Option<&str>,
        range: &Range,
        entrants: &Entrants,
    ) -> Result<Vec<String>, ApiError> {
        let which = match value {
            Some(value) => eq(text(name), value),
            None => compare(CompareOp::NotEq, text(name), ""),
        };
        let query = self.values(who, &[], vec![which])?;
        let rules = format!("correlation actors {}", fingerprint(entrants));
        let each = |all: &mut Vec<String>, row: &[u8]| {
            let (actor, _): (String, Vec<Value>) = line(row)?;
            if entrants.contains_key(&key(&actor)) {
                all.push(actor);
            }
            Ok(())
        };
        Ok(self.fold(&query, self.age(range), rules, each).await?.0)
    }
}

fn wanted(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

impl Correlation {
    /// The properties to look at.
    fn properties(&self) -> Result<Vec<String>, ApiError> {
        if self.what == What::Events {
            return Ok(vec![]);
        }
        let without = self.without.as_deref().unwrap_or(&[]);
        let mut names: Vec<String> = vec![];
        for name in self.names.iter().flatten() {
            if !name.is_empty() && !without.contains(name) && !names.contains(name) {
                names.push(name.clone());
            }
        }
        match names.len() {
            0 => Err(bad(
                "Choose at least one property in `funnelCorrelationNames`.",
            )),
            count if count > MAX_PROPERTIES => {
                Err(bad(format!("Choose at most {MAX_PROPERTIES} properties.")))
            }
            _ => Ok(names),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(counts: &[(&str, Counts)], all: Counts) -> Vec<String> {
        let found = counts
            .iter()
            .map(|(name, counts)| ((*name).to_owned(), None, *counts));
        let list = ranked(found, all);
        list.into_iter().map(|one| one.name).collect()
    }

    #[test]
    fn odds_by_hand() {
        // 3 * 3 / (2 * 2), and 1 * 2 / (4 * 3).
        assert_eq!(odds((2, 1), (3, 3)), 2.25);
        assert!((odds((0, 2), (3, 3)) - 1.0 / 6.0).abs() < 1e-12);
        assert_eq!(odds((3, 3), (3, 3)), 1.0);
    }

    #[test]
    fn strongest_first_and_no_accidents() {
        let all = (1000, 1000);
        let counts = [
            ("weak", (110, 100)),
            ("few", (24, 0)),
            ("enough", (25, 0)),
            ("bad", (1, 400)),
            ("nothing", (300, 300)),
        ];
        assert_eq!(names(&counts, all), ["bad", "enough", "weak"]);
        // With 100 people, 2 are enough.
        let small = [("one", (1, 0)), ("two", (2, 0))];
        assert_eq!(names(&small, (50, 50)), ["two"]);
        let many: Vec<_> = (0..200u64)
            .map(|n| (n.to_string(), None, (n + 100, 0)))
            .collect();
        let shown = ranked(
            many.into_iter().chain([("lost".into(), None, (0, 90))]),
            all,
        );
        assert_eq!(shown.len(), SHOWN + 1);
        assert!(shown.iter().any(|one| one.name == "lost"));
    }
}
