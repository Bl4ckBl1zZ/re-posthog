//! The definitions that server SDKs evaluate themselves.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use app_core::teams::Team;
use bytes::Bytes;
use serde_json::{Map, Value, json};

use crate::model::{self, CohortRow, FlagRow, MAX_JSON_DEPTH};
use crate::store::{Rows, weak_etag};
use crate::surveys::FLAG_PREFIX;

/// The body of `/flags/definitions`.
#[derive(Debug)]
pub struct LocalDefinitions {
    pub body: Bytes,
    pub etag: String,
}

struct CohortDefinition {
    properties: Value,
    refers_to: Vec<i64>,
}

pub fn build(team: &Team, rows: Rows) -> LocalDefinitions {
    let mut cohorts = HashMap::new();
    let mut malformed_cohorts = HashSet::new();
    for row in rows.cohorts {
        // Nor do SDKs of PostHog get such a flag. The server says that it fails.
        if row.undecodable {
            malformed_cohorts.insert(row.id);
            continue;
        }
        // SDKs ask the server about a cohort that is not in the answer.
        if row.is_static || model::has_behavioral_filter(&row.filters) {
            continue;
        }
        match definition(&row) {
            Some(cohort) => drop(cohorts.insert(row.id, cohort)),
            None => drop(malformed_cohorts.insert(row.id)),
        }
    }

    let mut left_out = Vec::new();
    let mut flags = Vec::new();
    for mut row in rows
        .flags
        .into_iter()
        .filter(|row| !row.has_encrypted_payloads && !row.key.starts_with(FLAG_PREFIX))
    {
        let used = is_supported(&row.filters).then(|| cohorts_of(&row.filters, &cohorts));
        match used {
            Some(used) if used.is_disjoint(&malformed_cohorts) => {
                let filters = std::mem::take(&mut row.filters);
                flags.push((row, filters, used));
            }
            _ => left_out.push((row.id, row.key)),
        }
    }

    // A dependency names a flag by id, and by key in old flags.
    let mut keys: HashMap<String, String> = left_out
        .iter()
        .map(|(id, key)| (id.to_string(), key.clone()))
        .collect();
    keys.extend(
        flags
            .iter()
            .map(|(row, _, _)| (row.id.to_string(), row.key.clone())),
    );
    let mut depends_on = BTreeMap::new();
    for (row, filters, _) in &mut flags {
        let mut found = Vec::new();
        for filter in flag_filters(filters) {
            let key = match &filter["key"] {
                Value::String(key) => key.clone(),
                other => other.to_string(),
            };
            let key = keys.get(&key).unwrap_or(&key).clone();
            found.push(key.clone());
            filter.insert("key".into(), key.into());
        }
        depends_on.insert(row.key.clone(), found);
    }

    let mut dropped: HashSet<String> = left_out.into_iter().map(|(_, key)| key).collect();
    let mut waiting: HashMap<String, Vec<String>> = HashMap::new();
    for (key, found) in &depends_on {
        for dependency in found {
            waiting
                .entry(dependency.clone())
                .or_default()
                .push(key.clone());
        }
    }
    let mut pending: Vec<String> = dropped.iter().cloned().collect();
    while let Some(key) = pending.pop() {
        for dependent in waiting.get(&key).into_iter().flatten() {
            if dropped.insert(dependent.clone()) {
                pending.push(dependent.clone());
            }
        }
    }
    flags.retain(|(row, _, _)| !dropped.contains(&row.key));
    depends_on.retain(|key, _| !dropped.contains(key));

    let mut chains = HashMap::new();
    let mut used_cohorts = BTreeMap::new();
    let mut answer = Vec::with_capacity(flags.len());
    for (row, mut filters, used) in flags {
        for filter in flag_filters(&mut filters) {
            let key = filter["key"].as_str().unwrap_or_default().to_owned();
            let chain = chains
                .entry(key.clone())
                .or_insert_with(|| chain(&key, &depends_on));
            filter.insert("dependency_chain".into(), chain.clone().into());
        }
        for id in used {
            if let Some(cohort) = cohorts.get(&id) {
                used_cohorts.insert(id.to_string(), &cohort.properties);
            }
        }
        answer.push(flag(team, row, filters));
    }
    let group_types: BTreeMap<String, String> = rows
        .group_types
        .into_iter()
        .map(|(name, index)| (index.to_string(), name))
        .collect();
    let body = json!({
        "flags": answer,
        "group_type_mapping": group_types,
        "cohorts": used_cohorts,
        "minimal_flag_called_events": false,
        "property_matching_version": 1,
        "null_counts_as_not_set": false,
        "timezone": team.timezone,
    });
    let body = Bytes::from(body.to_string());
    LocalDefinitions {
        etag: weak_etag(&body),
        body,
    }
}

fn flag(team: &Team, row: FlagRow, filters: Value) -> Value {
    let bucketing = Some(row.bucketing_identifier).filter(|by| by != "distinct_id");
    json!({
        "id": row.id,
        "team_id": team.id,
        "name": row.name,
        "key": row.key,
        "filters": filters,
        "deleted": false,
        "active": row.active,
        "ensure_experience_continuity": row.ensure_experience_continuity,
        "version": row.version,
        "evaluation_runtime": row.evaluation_runtime,
        "bucketing_identifier": bucketing,
        "evaluation_contexts": row.evaluation_contexts,
        "has_experiment": row.has_experiment,
    })
}

/// Whether SDKs can be given these filters at all.
fn is_supported(filters: &Value) -> bool {
    let optional_object = |name: &str| matches!(&filters[name], Value::Null | Value::Object(_));
    let valid_filter = |filter: &Value| {
        let reference = |value: &Value| value.is_string() || value.is_i64() || value.is_u64();
        filter.is_object()
            && match filter["type"].as_str() {
                Some("flag") => reference(&filter["key"]),
                Some("cohort") => model::cohort_id(&filter["value"]).is_some(),
                _ => true,
            }
    };
    let valid_list = |list: &Value, valid: &dyn Fn(&Value) -> bool| match list {
        Value::Null => true,
        Value::Array(items) => items.iter().all(valid),
        _ => false,
    };
    let valid_group =
        |group: &Value| group.is_object() && valid_list(&group["properties"], &valid_filter);
    model::is_version_1(filters)
        && model::depth_within(filters, MAX_JSON_DEPTH)
        && valid_list(&filters["groups"], &valid_group)
        && ["payloads", "holdout", "multivariate"]
            .into_iter()
            .all(optional_object)
        && valid_list(&filters["multivariate"]["variants"], &Value::is_object)
}

/// The filters on other flags.
fn flag_filters(filters: &mut Value) -> impl Iterator<Item = &mut Map<String, Value>> {
    let groups = filters.get_mut("groups").and_then(Value::as_array_mut);
    let groups = groups.into_iter().flatten();
    let filters = groups.filter_map(|group| group.get_mut("properties")?.as_array_mut());
    let filters = filters.flatten().filter_map(Value::as_object_mut);
    filters.filter(|filter| filter.get("type").is_some_and(|kind| kind == "flag"))
}

fn cohorts_of(filters: &Value, cohorts: &HashMap<i64, CohortDefinition>) -> HashSet<i64> {
    let groups = filters["groups"].as_array().into_iter().flatten();
    let filters = groups
        .filter_map(|group| group["properties"].as_array())
        .flatten();
    let filters = filters.filter(|filter| filter["type"] == "cohort");
    let mut pending: Vec<i64> = filters
        .filter_map(|filter| model::cohort_id(&filter["value"]))
        .collect();
    let mut found = HashSet::new();
    while let Some(id) = pending.pop() {
        if found.insert(id) {
            pending.extend(
                cohorts
                    .get(&id)
                    .into_iter()
                    .flat_map(|cohort| &cohort.refers_to),
            );
        }
    }
    found
}

/// None for a cohort that SDKs could not read.
fn definition(row: &CohortRow) -> Option<CohortDefinition> {
    if row.undecodable || !model::depth_within(&row.filters, MAX_JSON_DEPTH) {
        return None;
    }
    let properties = match row.filters.get("properties") {
        None | Some(Value::Null) => json!({}),
        Some(Value::Array(values)) => json!({"type": "AND", "values": values}),
        Some(properties) => properties.clone(),
    };
    let mut refers_to = Vec::new();
    let mut pending = vec![&properties];
    while let Some(node) = pending.pop() {
        let node = node.as_object()?;
        if node.is_empty() {
            continue;
        }
        if let Some(values) = node.get("values") {
            let kind = node.get("type")?.as_str()?.to_ascii_uppercase();
            if kind != "AND" && kind != "OR" {
                return None;
            }
            pending.extend(values.as_array()?);
            continue;
        }
        node.get("key")?;
        if node.get("type")? == "cohort" {
            refers_to.push(model::cohort_id(node.get("value")?)?);
        }
    }
    Some(CohortDefinition {
        properties,
        refers_to,
    })
}

/// The flag and all it depends on, in the order in which to evaluate them.
/// Empty when that is impossible: a cycle, or a flag that does not exist.
fn chain(key: &str, depends_on: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let itself = |other: &str| {
        depends_on
            .get(other)
            .is_some_and(|keys| keys.iter().any(|k| k == other))
    };
    if itself(key) {
        return vec![];
    }
    let mut chain = Vec::new();
    let mut started = BTreeSet::new();
    let mut done = BTreeSet::new();
    let mut pending = vec![(key, false)];
    while let Some((key, finished)) = pending.pop() {
        if finished {
            done.insert(key);
            chain.push(key.to_owned());
            continue;
        }
        if done.contains(key) {
            continue;
        }
        let Some(dependencies) = depends_on.get(key) else {
            return vec![];
        };
        if !started.insert(key) {
            return vec![];
        }
        pending.push((key, true));
        let others = dependencies.iter().rev().filter(|other| *other != key);
        pending.extend(others.map(|key| (key.as_str(), false)));
    }
    chain
}
