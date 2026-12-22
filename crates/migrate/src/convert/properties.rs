//! Property filters: as a map, as a list, and as nested groups.
//! Rules: `clean_properties` and `mixins/property.py`.

use serde_json::{Map, Value, json};

use super::Notes;
use super::fields::{is_blank, join, to_int, unpack_noted};
use super::nodes::{enum_values, quoted};

const PRODUCT_TYPES: &[&str] = &[
    "event",
    "person",
    "cohort",
    "group",
    "element",
    "session",
    "hogql",
    "feature",
    "event_metadata",
    "person_metadata",
    "empty",
];

pub fn group_operator(value: &Value) -> Option<&'static str> {
    // `PropertyOperatorType(group["type"].upper())` in `mixins/property.py`.
    match value.get("type")?.as_str()? {
        t if t.eq_ignore_ascii_case("and") => Some("AND"),
        t if t.eq_ignore_ascii_case("or") => Some("OR"),
        _ => None,
    }
}

pub fn is_group(value: &Value) -> bool {
    group_operator(value).is_some()
}

/// `{"utm_medium__icontains": "email"}`. The suffix counts only if it is an operator:
/// PostHog cuts at the first `__`, which breaks keys that contain one (no proof).
fn from_pair(key: &str, value: Value, default_type: &str) -> Value {
    let (key, operator) = match key.rsplit_once("__") {
        Some((name, op)) if !name.is_empty() && enum_values("PropertyOperator").contains(&op) => {
            (name, op)
        }
        _ => (key, "exact"),
    };
    json!({"key": key, "value": value, "operator": operator, "type": default_type})
}

/// The filters of an old map, or of a single filter that was stored without a list.
fn from_map(
    map: Map<String, Value>,
    default_type: &str,
    path: &str,
    notes: &mut Notes,
) -> Vec<Value> {
    let is_filter = map.get("key").is_some_and(|k| !is_blank(k))
        && ["value", "values", "operator", "type"]
            .iter()
            .any(|k| map.contains_key(*k));
    if is_filter {
        // No proof: nothing in PostHog reads this, but it can mean only one thing.
        notes.changed(path, "a single filter, put into a list");
        return vec![Value::Object(map)];
    }
    if map.len() > 1 {
        // `clean_properties` reads only maps with one key; `mixins` read them all.
        notes.changed(path, "old map with several filters, all of them must match");
    } else {
        notes.changed(path, "old map form, now a list");
    }
    map.into_iter()
        .map(|(key, value)| from_pair(&key, value, default_type))
        .collect()
}

/// Cleans one filter. `false` means that it was an empty placeholder.
pub fn clean_leaf(leaf: &mut Value, default_type: &str, path: &str, notes: &mut Notes) -> bool {
    let Value::Object(map) = leaf else {
        if leaf.is_null() {
            return false;
        }
        notes.block(path, "not a property filter");
        return true;
    };
    map.retain(|_, v| !v.is_null());
    if map.is_empty() {
        return false;
    }

    match map.get("type").and_then(Value::as_str) {
        Some("events") => {
            map.insert("type".into(), "event".into());
            notes.changed(&join(path, "type"), "`events` is now `event`");
        }
        Some("precalculated-cohort" | "static-cohort" | "dynamic-cohort") => {
            map.insert("type".into(), "cohort".into());
            notes.changed(&join(path, "type"), "every kind of cohort is now `cohort`");
        }
        None if !map.contains_key("type") => {
            map.insert("type".into(), default_type.into());
            notes.changed(
                &join(path, "type"),
                format!("missing, read as `{default_type}`"),
            );
        }
        _ => {}
    }
    if !map.contains_key("value")
        && let Some(values) = map.remove("values")
    {
        map.insert("value".into(), values);
        notes.changed(&join(path, "values"), "`values` is now `value`");
    }
    if let Some(Value::Array(items)) = map.get_mut("value") {
        let before = items.len();
        items.retain(|v| !v.is_null());
        if items.len() < before {
            notes.changed(&join(path, "value"), "empty entries left out");
        }
    }
    if let Some(n) = map.get("key").and_then(Value::as_number) {
        let key = n.to_string();
        map.insert("key".into(), key.into());
        notes.changed(&join(path, "key"), "number written as text");
    }

    let kind = map
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if kind == "cohort" {
        clean_cohort(map, path, notes);
    } else if kind == "hogql" {
        if map.remove("operator").is_some() {
            notes.changed(&join(path, "operator"), "SQL filters have no operator");
        }
    } else if kind != "empty" && !map.contains_key("operator") {
        map.insert("operator".into(), "exact".into());
        notes.changed(&join(path, "operator"), "missing, read as `exact`");
    }

    if kind != "cohort" {
        match map.get("negation") {
            Some(Value::Bool(false)) => {
                map.remove("negation");
                notes.changed(&join(path, "negation"), "`false` is the default");
            }
            Some(_) => notes.block(
                &join(path, "negation"),
                "only a cohort filter can be negated",
            ),
            None => {}
        }
    }
    if kind == "group" {
        match map.get("group_type_index").map(|v| (v.is_i64(), to_int(v))) {
            Some((true, _)) => {}
            Some((false, Some(index))) => {
                map.insert("group_type_index".into(), index.into());
                notes.changed(&join(path, "group_type_index"), "text, now a number");
            }
            // `VALIDATE_PROP_TYPES` in `posthog/models/property/property.py`.
            _ => notes.block(path, "a group filter needs to say which group type"),
        }
    }
    true
}

fn clean_cohort(map: &mut Map<String, Value>, path: &str, notes: &mut Notes) {
    if map.get("key").and_then(Value::as_str) != Some("id") {
        map.insert("key".into(), "id".into());
        notes.changed(&join(path, "key"), "the key of a cohort filter is `id`");
    }
    // `posthog/hogql/property.py`: negated if either says so, any other operator is `in`.
    let negation = map.remove("negation");
    let operator = map.get("operator").and_then(Value::as_str);
    let negated = negation.as_ref().and_then(super::fields::to_bool) == Some(true)
        || operator == Some("not_in");
    let wanted = if negated { "not_in" } else { "in" };
    let path_operator = join(path, "operator");
    if negated && operator != Some("not_in") {
        // `clean_property` loses it, so PostHog shows the people in the cohort.
        let message = "negated, now `not_in`. PostHog's own conversion lost the negation";
        notes.lossy(&path_operator, message);
        map.insert("operator".into(), wanted.into());
    } else if negation.is_some() || operator != Some(wanted) {
        notes.changed(&path_operator, "a cohort filter uses `in` or `not_in`");
        map.insert("operator".into(), wanted.into());
    }
    let id = match map.get("value") {
        // A list with one id: `_get_referenced_cohort_type` in `cohorts/.../validation.py`.
        Some(Value::Array(items)) if items.len() == 1 => to_int(&items[0]),
        Some(value) => to_int(value),
        None => None,
    };
    match id {
        Some(id) if map.get("value") != Some(&id.into()) => {
            map.insert("value".into(), id.into());
            notes.changed(&join(path, "value"), "cohort id, now a number");
        }
        Some(_) => {}
        None => notes.block(&join(path, "value"), "not the id of a cohort"),
    }
}

/// A type that belongs to a product we do not have is kept and blocks the insight.
pub fn check_supported(leaf: &Value, path: &str, notes: &mut Notes) {
    if let Some(kind) = leaf.get("type").and_then(Value::as_str)
        && !PRODUCT_TYPES.contains(&kind)
    {
        notes.block(
            &join(path, "type"),
            format!("filters of type {} are not supported", quoted(kind)),
        );
    }
}

/// Cleans groups at any depth. The filters inside a group may be mixed with groups.
pub fn clean_group(group: &mut Value, default_type: &str, path: &str, notes: &mut Notes) {
    let Some(operator) = group_operator(group) else {
        return;
    };
    if group["type"] != operator {
        group["type"] = operator.into();
        notes.changed(&join(path, "type"), "written in capitals");
    }
    let path = join(path, "values");
    let values = match group.get_mut("values").map(Value::take) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items,
        Some(other) => {
            group["values"] = other;
            notes.block(&path, "not a list");
            return;
        }
    };
    group["values"] = clean_list(values, default_type, &path, notes).into();
}

pub fn clean_list(
    items: Vec<Value>,
    default_type: &str,
    path: &str,
    notes: &mut Notes,
) -> Vec<Value> {
    let mut result = Vec::with_capacity(items.len());
    for (i, mut item) in items.into_iter().enumerate() {
        let path = format!("{path}[{i}]");
        if is_group(&item) {
            clean_group(&mut item, default_type, &path, notes);
            result.push(item);
        } else if clean_leaf(&mut item, default_type, &path, notes) {
            result.push(item);
        } else {
            notes.changed(&path, "empty filter left out");
        }
    }
    result
}

/// The filters of a whole insight: always a group of groups.
pub fn global(raw: Option<Value>, path: &str, notes: &mut Notes) -> Option<Value> {
    let raw = unpack_noted(raw?, path, notes);
    let group = match raw {
        Value::Array(items) => json!({"type": "AND", "values": [{"type": "AND", "values": items}]}),
        Value::Object(_) if is_group(&raw) => raw,
        Value::Object(map) => {
            let items = from_map(map, "event", path, notes);
            json!({"type": "AND", "values": [{"type": "AND", "values": items}]})
        }
        other => {
            notes.block(path, "filters that cannot be read");
            return Some(other);
        }
    };
    let mut group = group;
    clean_group(&mut group, "event", path, notes);
    let operator = group["type"].clone();
    match group["values"].take() {
        Value::Array(values) if values.iter().any(is_group) => {
            // Filters next to groups: each gets its own group.
            group["values"] = values
                .into_iter()
                .map(|v| {
                    if is_group(&v) {
                        v
                    } else {
                        json!({"type": "AND", "values": [v]})
                    }
                })
                .collect();
        }
        Value::Array(values) => {
            group = json!({"type": "AND", "values": [{"type": operator, "values": values}]});
        }
        other => group["values"] = other,
    }
    Some(group)
}

/// The filters of one event or action: a plain list, all of which must match.
pub fn entity(
    raw: Option<Value>,
    default_type: &str,
    path: &str,
    notes: &mut Notes,
) -> Option<Vec<Value>> {
    let items = match unpack_noted(raw?, path, notes) {
        Value::Array(items) => items,
        group @ Value::Object(_) if is_group(&group) => {
            let mut leaves = Vec::new();
            if !flatten_and(group, &mut leaves) {
                notes.block(
                    path,
                    "filters joined with OR are not possible on one event or action",
                );
            }
            notes.changed(path, "group form, now a list");
            leaves
        }
        Value::Object(map) => from_map(map, default_type, path, notes),
        _ => {
            notes.block(path, "filters that cannot be read");
            return None;
        }
    };
    let clean = clean_list(items, default_type, path, notes);
    (!clean.is_empty()).then_some(clean)
}

/// Collects the filters of nested AND groups. A group with one entry means the same
/// under OR. Returns `false` if a real OR or something unreadable is inside; that
/// part is then kept as it is.
pub fn flatten_and(value: Value, leaves: &mut Vec<Value>) -> bool {
    let Some(operator) = group_operator(&value) else {
        leaves.push(value);
        return true;
    };
    match value.get("values") {
        None | Some(Value::Null) => true,
        Some(Value::Array(items)) if operator == "AND" || items.len() <= 1 => {
            let items = items.clone();
            // Not `all`, which stops at the first one that does not fit.
            let mut ok = true;
            for item in items {
                ok &= flatten_and(item, leaves);
            }
            ok
        }
        _ => {
            leaves.push(value);
            false
        }
    }
}
