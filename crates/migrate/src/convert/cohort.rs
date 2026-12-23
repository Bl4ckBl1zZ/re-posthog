//! Cohorts: `filters` (current), `groups` (oldest) and `query`.
//! Rules: `Cohort.properties` and `legacy_groups_to_filters` in
//! `products/cohorts/backend/models`, and the validation in `posthog/api/cohort.py`.
//!
//! PostHog has two readers for `filters`: insights (`parse_property_group_data`,
//! `hogql_cohort_query.py`) and the flags server (`rust/feature-flags/src/cohorts`), and
//! they do not always agree. Where they differ the stored form stays, with a note, so
//! that both of ours can give the same answer as theirs. The outcome is about insights;
//! flags read the stored form themselves.

use std::fmt;

use serde_json::{Map, Value, json};

use super::fields::{Fields, free_key, is_blank, join, to_bool, to_int, unpack_noted};
use super::flag::OPERATORS;
use super::nodes::{check_date, enum_values, quoted};
use super::properties::group_operator;
use super::upgrade::{inspect, upgrade};
use super::{Conversion, Notes, deep_failure, too_deep};

/// The columns of `posthog_cohort` that say who is in it.
#[derive(Clone, Copy, Default)]
pub struct CohortRow<'a> {
    pub filters: Option<&'a Value>,
    pub groups: Option<&'a Value>,
    pub query: Option<&'a Value>,
    pub is_static: bool,
}

/// Without the stored JSON, which can hold customer data.
impl fmt::Debug for CohortRow<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CohortRow")
            .field("is_static", &self.is_static)
            .finish_non_exhaustive()
    }
}

/// Behavioural kinds with the fields that each needs
/// (`VALIDATE_BEHAVIORAL_PROP_TYPES` in `posthog/models/property/property.py`).
const BEHAVIORAL: &[(&str, &[&str])] = &[
    ("performed_event", &[]),
    ("performed_event_multiple", &["operator_value"]),
    ("performed_event_first_time", &[]),
    (
        "performed_event_sequence",
        &[
            "seq_event_type",
            "seq_event",
            "seq_time_value",
            "seq_time_interval",
        ],
    ),
    (
        "performed_event_regularly",
        &[
            "time_value",
            "time_interval",
            "operator_value",
            "min_periods",
            "total_periods",
        ],
    ),
    (
        "stopped_performing_event",
        &[
            "time_value",
            "time_interval",
            "seq_time_value",
            "seq_time_interval",
        ],
    ),
    (
        "restarted_performing_event",
        &[
            "time_value",
            "time_interval",
            "seq_time_value",
            "seq_time_interval",
        ],
    ),
];

const NUMBERS: &[&str] = &[
    "time_value",
    "operator_value",
    "seq_time_value",
    "total_periods",
    "min_periods",
];

const LEAF_KEYS: &[&str] = &["type", "key", "value", "operator", "negation"];
const BEHAVIORAL_KEYS: &[&str] = &[
    "event_type",
    "time_value",
    "time_interval",
    "operator_value",
    "seq_time_interval",
    "seq_time_value",
    "seq_event",
    "seq_event_type",
    "total_periods",
    "min_periods",
    "event_filters",
    "explicit_datetime",
    "explicit_datetime_to",
];

/// The columns `filters` and `query` of ours from the value of [`convert_cohort`]. What could
/// not be converted is kept whole in `filters`, where nothing can read it.
pub fn cohort_columns(value: Value) -> (Value, Value) {
    let or_empty = |value: Value| if value.is_null() { json!({}) } else { value };
    match value {
        Value::Object(mut row) if row.get("groups").is_none_or(is_blank) => {
            let mut take = |name: &str| row.remove(name).unwrap_or(Value::Null);
            let query = take("query");
            (or_empty(take("filters")), query)
        }
        other => (or_empty(other), Value::Null),
    }
}

/// The value is `{"filters": ..., "query": ...}` for the columns of the same name, see
/// [`cohort_columns`].
pub fn convert_cohort(row: CohortRow) -> Conversion {
    if [row.filters, row.groups, row.query]
        .into_iter()
        .flatten()
        .any(too_deep)
    {
        return deep_failure();
    }
    let mut notes = Notes::default();
    if row.is_static {
        return static_cohort(row, notes);
    }
    let original = || json!({"filters": row.filters, "groups": row.groups, "query": row.query});
    // Text is not unpacked: neither reader takes `filters` like that.
    let filters = row.filters.filter(|f| !is_blank(f)).cloned();
    let mut set = |column: Option<&Value>, name: &str| {
        let value = unpack_noted(column?.clone(), name, &mut notes);
        (!is_blank(&value)).then_some(value)
    };
    let groups = set(row.groups, "groups");
    let mut query = set(row.query, "query");
    if let Some(query) = &mut query {
        upgrade(query, "query", &mut notes);
        inspect(query, "query", false, &mut notes);
    }
    let filters = match (filters, groups) {
        (Some(filters), groups) => {
            if groups.is_some() {
                notes.changed("groups", "left out, `filters` decides");
            }
            Some(current(filters, &mut notes))
        }
        (None, Some(groups)) => Some(from_groups(groups, &mut notes)),
        (None, None) => {
            if query.is_none() {
                notes.fail("", "a cohort without any conditions");
            }
            // The flags server fails on `{}` and sees nobody in null.
            row.filters.filter(|f| f.is_object()).cloned()
        }
    };
    notes.finish(json!({"filters": filters, "query": query}), original)
}

/// A static cohort is a list of people, for insights (`get_static_cohort_condition`) and
/// for flags. Its columns only say where the people came from, if anything.
fn static_cohort(row: CohortRow, mut notes: Notes) -> Conversion {
    let set = |column: Option<&Value>| column.is_some_and(|c| !is_blank(c));
    for (name, column) in [("filters", row.filters), ("query", row.query)] {
        if set(column) {
            let message = "a static cohort is its list of people, this is kept and not read";
            notes.unused(name, message);
        }
    }
    if set(row.groups) {
        notes.changed("groups", "left out, a static cohort is its list of people");
    }
    let value = json!({"filters": row.filters, "query": row.query});
    notes.finish(value, || Value::Null)
}

/// The key that tells flags to see nobody in a cohort, as PostHog's flags server does
/// when only the old `groups` were stored. It goes away when someone edits the cohort.
const FROM_GROUPS: &str = "from_legacy_groups";

fn current(filters: Value, notes: &mut Notes) -> Value {
    let Value::Object(mut filters) = filters else {
        notes.fail("filters", "not an object");
        return Value::Null;
    };
    let path = "filters.properties";
    let properties = filters.get_mut("properties").filter(|p| !is_blank(p));
    let Some(properties) = properties else {
        notes.fail(path, "a cohort without any conditions");
        return Value::Null;
    };
    match properties {
        Value::Array(items) => {
            let message = "a list. Insights in PostHog need all of it to match, flags on this \
                           cohort fail there; kept";
            notes.unused(path, message);
            for (i, item) in items.iter_mut().enumerate() {
                let path = format!("{path}[{i}]");
                if group_operator(item).is_some() {
                    notes.block(&path, "a group in a list without a group around it");
                }
                clean(item, &path, false, notes);
            }
            for_insights(&json!({"type": "AND", "values": items}), path, notes);
        }
        group if group_operator(group).is_some() => {
            clean(group, path, false, notes);
            if count_leaves(group) == 0 {
                notes.fail(path, "a cohort without any conditions");
            }
            for_insights(group, path, notes);
        }
        _ => notes.block(path, "neither a group nor a list of conditions"),
    }
    match filters
        .get("filterTestAccounts")
        .map(|v| (v.is_boolean(), to_bool(v)))
    {
        None | Some((true, _)) => {}
        Some((_, Some(on))) => {
            filters.insert("filterTestAccounts".into(), on.into());
            let message = "stored as another type, now a boolean";
            notes.changed("filters.filterTestAccounts", message);
        }
        Some((_, None)) => {
            if filters
                .remove("filterTestAccounts")
                .is_some_and(|v| !is_blank(&v))
            {
                notes.lossy(
                    "filters.filterTestAccounts",
                    "neither true nor false, left out",
                );
            }
        }
    }
    for key in filters.keys() {
        if !["properties", "filterTestAccounts", FROM_GROUPS].contains(&key.as_str()) {
            let path = free_key("filters", filters.keys(), key);
            notes.unused(&path, "unknown key, kept and not used");
        }
    }
    filters.into()
}

/// What insights refuse although each condition can be read (`build_conditions`).
fn for_insights(tree: &Value, path: &str, notes: &mut Notes) {
    if is_negated(tree, path, notes) {
        // Flags have no such rule.
        let message = "says only who is not in it. Insights in PostHog refuse that, flags do \
                       not; kept";
        notes.block(path, message);
    }
}

/// Whether insights would subtract this part from something.
fn is_negated(node: &Value, path: &str, notes: &mut Notes) -> bool {
    let Some(operator) = group_operator(node) else {
        // `expand_cohort_property` in `parse.py` reads both, but only for this type.
        let not_in = node["type"] == "cohort" && node["operator"] == "not_in";
        return not_in || node.get("negation").and_then(to_bool) == Some(true);
    };
    let path = join(path, "values");
    let items = node.get("values").and_then(Value::as_array);
    let items = items.map_or(&[][..], Vec::as_slice);
    if items.is_empty() {
        let message = "a group without conditions. Insights in PostHog refuse that, flags read \
                       AND as everyone and OR as nobody; kept";
        notes.block(&path, message);
        return false;
    }
    let mut negated = 0;
    for (i, item) in items.iter().enumerate() {
        negated += usize::from(is_negated(item, &format!("{path}[{i}]"), notes));
    }
    negated == items.len() || (operator == "OR" && negated > 0)
}

fn count_leaves(node: &Value) -> usize {
    if group_operator(node).is_none() {
        return 1;
    }
    node["values"]
        .as_array()
        .map_or(0, |v| v.iter().map(count_leaves).sum())
}

/// The oldest form. If one group cannot be converted, none is: a cohort that lost a
/// condition holds the wrong people, and a flag may use it.
fn from_groups(groups: Value, notes: &mut Notes) -> Value {
    let Value::Array(groups) = groups else {
        notes.fail("groups", "not a list");
        return Value::Null;
    };
    // `evaluate_single_cohort` reads only `filters`, while `Cohort.properties` reads both.
    let message = "converted to `filters` for insights. PostHog's flags server does not read \
                   `groups`, so flags see nobody in this cohort, there and here, until someone \
                   edits it (`from_legacy_groups`)";
    notes.lossy("groups", message);
    let mut values = Vec::new();
    for (i, group) in groups.into_iter().enumerate() {
        let path = format!("groups[{i}]");
        let Value::Object(map) = group else {
            notes.fail(&path, "not a group");
            continue;
        };
        let mut f = Fields::new(map, &path);
        let properties = f.raw("properties").filter(is_truthy);
        let properties = properties.map(|v| unpack_noted(v, &f.at("properties"), notes));
        let action = f.raw("action_id").filter(is_truthy);
        let event = f.raw("event_id").filter(is_truthy);
        let has_event = action.is_some() || event.is_some();
        let mut group = if let Some(properties) = properties {
            if has_event {
                notes.lossy(
                    &path,
                    "the event was ignored next to properties, and still is",
                );
            }
            properties_group(properties, &f.at("properties"), notes)
        } else if has_event {
            json!({"type": "AND", "values": [event_leaf(&mut f, action, event, notes)]})
        } else {
            notes.fail(&path, "a group without properties, action or event");
            continue;
        };
        for key in ["start_date", "end_date"] {
            if f.take(key).is_some() {
                notes.lossy(
                    &f.at(key),
                    "never had an effect in later versions, left out",
                );
            }
        }
        f.finish(
            notes,
            &[
                "label",
                "name",
                "id",
                "matchType",
                "days",
                "count",
                "count_operator",
            ],
        );
        clean(&mut group, &path, true, notes);
        if count_leaves(&group) == 0 {
            notes.fail(&path, "a group without any conditions");
        }
        values.push(group);
    }
    let tree = json!({"type": "OR", "values": values});
    for_insights(&tree, "groups", notes);
    json!({"properties": tree, FROM_GROUPS: true})
}

fn properties_group(properties: Value, path: &str, notes: &mut Notes) -> Value {
    let person = |leaf: &mut Value| {
        // `event` was written by mistake, a cohort looks at persons (`Cohort.properties`).
        if let Value::Object(leaf) = leaf
            && leaf.get("type").is_none_or(|t| t.is_null() || t == "event")
        {
            leaf.insert("type".into(), "person".into());
        }
    };
    match properties {
        Value::Array(mut items) => {
            items.iter_mut().for_each(person);
            json!({"type": "AND", "values": items})
        }
        group if group_operator(&group).is_some() => group,
        // Not split at `__`, and `key` is a name like any other.
        Value::Object(map) if !map.contains_key("type") && !map.contains_key("values") => {
            notes.changed(path, "old map form, now a list");
            let person = |(key, value)| json!({"key": key, "value": value, "type": "person", "operator": "exact"});
            json!({"type": "AND", "values": map.into_iter().map(person).collect::<Vec<_>>()})
        }
        _ => {
            notes.fail(path, "filters that cannot be read");
            Value::Null
        }
    }
}

/// Python's idea of a true value.
fn is_truthy(value: &Value) -> bool {
    !is_blank(value) && *value != false && value.as_f64() != Some(0.0)
}

enum PythonInt {
    Is(i64),
    /// `ValueError`: text that is no number.
    NoNumber,
    /// `TypeError`
    WrongType,
}

/// `int(value)`: cuts off a fraction, but reads no fraction in text.
fn python_int(value: &Value) -> PythonInt {
    match value {
        Value::Bool(b) => PythonInt::Is(i64::from(*b)),
        Value::Number(n) => match n.as_i64().or(n.as_f64().map(|f| f as i64)) {
            Some(n) => PythonInt::Is(n),
            None => PythonInt::NoNumber,
        },
        Value::String(s) => s.trim().parse().map_or(PythonInt::NoNumber, PythonInt::Is),
        _ => PythonInt::WrongType,
    }
}

/// `Cohort.properties`, and `hogql_cohort_query.py` for what is refused later.
fn event_leaf(
    f: &mut Fields,
    action: Option<Value>,
    event: Option<Value>,
    notes: &mut Notes,
) -> Value {
    if action.is_some() && event.is_some() {
        notes.lossy(
            &f.at("event_id"),
            "ignored next to `action_id`, and still is",
        );
    }
    let (key, event_type) = match (action, event) {
        (Some(action), _) => {
            let PythonInt::Is(id) = python_int(&action) else {
                notes.fail(&f.at("action_id"), "not the id of an action");
                return Value::Null;
            };
            (Value::from(id), "actions")
        }
        (None, event) => {
            let event = event.unwrap_or_default();
            if !event.is_string() {
                notes.fail(&f.at("event_id"), "not the name of an event");
            }
            (event, "events")
        }
    };
    let stored = f.raw("count").filter(is_truthy);
    let count = match stored.as_ref().map(python_int) {
        None => 0,
        Some(PythonInt::Is(count)) => count.max(0),
        Some(PythonInt::NoNumber) => 0,
        Some(PythonInt::WrongType) => {
            notes.fail(&f.at("count"), "not a number");
            0
        }
    };
    if let Some(stored) = stored.filter(|s| *s != count) {
        let message = format!("read as {count}, as in PostHog");
        if to_int(&stored) == Some(count) {
            notes.changed(&f.at("count"), message);
        } else {
            notes.lossy(&f.at("count"), message);
        }
    }
    let stored = f.raw("days").filter(is_truthy);
    let days = match stored.as_ref().map(python_int) {
        None => 365,
        Some(PythonInt::Is(days)) if days > 0 => days,
        _ => {
            notes.fail(&f.at("days"), "not a number of days");
            0
        }
    };
    if stored.is_some_and(|s| s != days) {
        notes.changed(&f.at("days"), format!("read as {days}, as in PostHog"));
    }
    let mut leaf = json!({
        "type": "behavioral",
        "key": key,
        "value": if count > 0 { "performed_event_multiple" } else { "performed_event" },
        "event_type": event_type,
        "time_value": days,
        "time_interval": "day",
    });
    let operator = f.raw("count_operator").filter(|o| !o.is_null());
    if count > 0 {
        // A missing one means exactly.
        let operator = operator.unwrap_or_else(|| "eq".into());
        if !operator.as_str().is_some_and(|o| MULTIPLE.contains(&o)) {
            notes.fail(
                &f.at("count_operator"),
                "not an operator that PostHog knows",
            );
        }
        leaf["operator_value"] = count.into();
        leaf["operator"] = operator;
    } else if operator.is_some() {
        notes.changed(
            &f.at("count_operator"),
            "left out, it has no effect without `count`",
        );
    }
    leaf
}

/// The operators of `get_performed_event_multiple`.
const MULTIPLE: &[&str] = &["gte", "lte", "gt", "lt", "eq", "exact"];

/// Goes through a tree of conditions. `old` is a tree made from `groups`, which only
/// insights read, so it gets the current form. Another tree keeps what the two readers
/// see differently.
fn clean(node: &mut Value, path: &str, old: bool, notes: &mut Notes) {
    let Some(operator) = group_operator(node) else {
        return clean_leaf(node, path, old, notes);
    };
    if node["type"] != operator {
        if old {
            node["type"] = operator.into();
        } else {
            let message =
                "small letters. Flags in PostHog cannot read this group, insights can; kept";
            notes.unused(&join(path, "type"), message);
        }
    }
    let path = join(path, "values");
    match node.get_mut("values") {
        Some(Value::Array(items)) => {
            if old {
                let count = items.len();
                items.retain(|v| !is_blank(v));
                if items.len() < count {
                    notes.changed(&path, "empty conditions left out");
                }
            } else {
                let groups = items.iter().filter(|i| group_operator(i).is_some()).count();
                if groups > 0 && groups < items.len() {
                    // `parse_property_group_list`
                    let message = "groups next to conditions. Insights in PostHog refuse that, \
                                   flags do not; kept";
                    notes.block(&path, message);
                }
            }
            for (i, item) in items.iter_mut().enumerate() {
                clean(item, &format!("{path}[{i}]"), old, notes);
            }
        }
        None | Some(Value::Null) if old => node["values"] = json!([]),
        _ if old => notes.fail(&path, "not a list"),
        _ => notes.block(&path, "not a list"),
    }
}

fn clean_leaf(leaf: &mut Value, path: &str, old: bool, notes: &mut Notes) {
    let map = match leaf {
        Value::Object(map) if old || !map.is_empty() => map,
        _ if old => return notes.fail(path, "not a condition"),
        _ => return notes.block(path, "not a condition"),
    };
    // Calculated by PostHog from the rest.
    for key in ["bytecode", "bytecode_error", "conditionHash"] {
        if map.remove(key).is_some_and(|v| !v.is_null()) {
            notes.changed(&join(path, key), "calculated by PostHog, left out");
        }
    }
    map.retain(|_, v| !v.is_null());
    if !map.contains_key("type") {
        // `Property` reads it as an event, which a cohort cannot have.
        return notes.block(&join(path, "type"), "missing");
    }
    if let Some(negation) = map.get("negation")
        && !negation.is_boolean()
    {
        let path = join(path, "negation");
        match to_bool(negation) {
            _ if !old => {
                let message = "not a boolean. Flags on this cohort fail in PostHog, insights \
                               read the text; kept";
                notes.unused(&path, message);
            }
            Some(on) => {
                map.insert("negation".into(), on.into());
                notes.changed(&path, "stored as another type, now a boolean");
            }
            None => notes.block(&path, "neither true nor false"),
        }
    }
    let kind = map["type"].as_str().unwrap_or_default().to_owned();
    match kind.as_str() {
        "person" | "person_metadata" => person_leaf(map, path, old, notes),
        "cohort" | "static-cohort" | "precalculated-cohort" | "dynamic-cohort" => {
            if old {
                old_cohort_leaf(map, path, notes);
            } else {
                cohort_leaf(map, path, notes);
            }
        }
        "behavioral" => behavioral_leaf(map, path, notes),
        other => {
            let message = format!(
                "conditions of type {} are not possible in a cohort",
                quoted(other)
            );
            notes.block(&join(path, "type"), message);
        }
    }
    let extra = if kind == "behavioral" {
        BEHAVIORAL_KEYS
    } else {
        &[]
    };
    for key in map
        .keys()
        .filter(|k| !LEAF_KEYS.contains(&k.as_str()) && !extra.contains(&k.as_str()))
    {
        let path = free_key(path, map.keys(), key);
        notes.unused(&path, "unknown key, kept and not used");
    }
}

fn person_leaf(map: &mut Map<String, Value>, path: &str, old: bool, notes: &mut Notes) {
    match map.get("key") {
        Some(Value::String(_)) => {}
        Some(Value::Number(n)) => {
            let key = n.to_string();
            map.insert("key".into(), key.into());
            notes.changed(&join(path, "key"), "number written as text");
        }
        _ => notes.block(&join(path, "key"), "the name of the property is missing"),
    }
    if !map.contains_key("operator") {
        map.insert("operator".into(), "exact".into());
        notes.changed(&join(path, "operator"), "missing, read as `exact`");
    }
    let operator = map["operator"].as_str().unwrap_or_default().to_owned();
    if !enum_values("PropertyOperator").contains(&operator.as_str()) {
        notes.block(
            &join(path, "operator"),
            format!("{} is not a known operator", quoted(&operator)),
        );
    }
    if !old {
        two_readers(map, &operator, path, notes);
    }
    // `_single_value_operator_value` in `posthog/api/cohort.py`.
    let one_text = [
        "contains",
        "starts_with",
        "ends_with",
        "is_date_",
        "semver_",
    ];
    if old
        && one_text.iter().any(|o| operator.contains(o))
        && !operator.ends_with("_multi")
        && let Some(Value::Array(items)) = map.get_mut("value")
        && let [Value::String(text)] = &mut items[..]
    {
        let text = std::mem::take(text);
        map.insert("value".into(), text.into());
        notes.changed(
            &join(path, "value"),
            "a list with one entry, now that entry",
        );
    }
    if !map.contains_key("value") && !matches!(operator.as_str(), "is_set" | "is_not_set") {
        notes.block(&join(path, "value"), "missing");
    }
}

/// `match_property` compared with `property_to_expr`.
fn two_readers(map: &Map<String, Value>, operator: &str, path: &str, notes: &mut Notes) {
    let takes_list = [
        "exact",
        "is_not",
        "is_set",
        "is_not_set",
        "between",
        "not_between",
    ];
    let message = if !OPERATORS.contains(&operator) {
        "an operator that flags in PostHog cannot read, so flags on this cohort fail there; kept"
    } else if ["in", "not_in", "flag_evaluates_to"].contains(&operator) {
        "flags in PostHog never match this operator on a person, insights do; kept"
    } else if map.get("value").is_some_and(Value::is_array)
        && !takes_list.contains(&operator)
        && !operator.ends_with("_multi")
    {
        "used with a list. Insights in PostHog try each entry, flags take the list as one text; kept"
    } else {
        return;
    };
    notes.unused(&join(path, "operator"), message);
}

/// For insights either `not_in` or `negation` negates (`expand_cohort_property`), and any
/// other operator is ignored. The old kinds are not expanded, so there only `negation`
/// counts (`unwrap_cohort`). Flags read `operator`, and reverse the result with `negation`
/// (`evaluate_cohort_filter`).
fn cohort_leaf(map: &mut Map<String, Value>, path: &str, notes: &mut Notes) {
    if !map.contains_key("key") {
        notes.block(&join(path, "key"), "missing");
    }
    let old_kind = map.get("type").is_some_and(|t| t != "cohort");
    if old_kind {
        let message = "an old kind of cohort condition. Flags in PostHog see nobody in it, \
                       insights read it like `cohort`; kept";
        notes.unused(&join(path, "type"), message);
    }
    let known = |operator: &str| OPERATORS.contains(&operator);
    let message = match map.get("operator").map(|o| o.as_str().unwrap_or_default()) {
        None | Some("in") => "",
        Some("not_in") if old_kind => {
            "insights in PostHog ignore it on an old kind of cohort condition, and read only \
             `negation`; kept"
        }
        Some("not_in") if map.get("negation").and_then(to_bool) == Some(true) => {
            "next to `negation`. In PostHog's insights that is still negated, in flags they \
             cancel out; kept"
        }
        Some("not_in") => "",
        Some(other) if known(other) => {
            "insights in PostHog ignore it, flags never match it before `negation`; kept"
        }
        Some(_) => "insights in PostHog ignore it, flags on this cohort fail; kept",
    };
    if !message.is_empty() {
        notes.unused(&join(path, "operator"), message);
    }
    let path = join(path, "value");
    let value = map.get("value").cloned().unwrap_or_default();
    // `get_cohort_id`
    let id = match &value {
        Value::Number(number) => number.as_i64().and_then(|n| i32::try_from(n).ok()),
        Value::String(text) => text.parse().ok(),
        _ => None,
    };
    match id {
        Some(id) if value.is_string() => {
            map.insert("value".into(), id.into());
            notes.changed(&path, "cohort id, now a number");
        }
        Some(_) => {}
        None if to_int(&value).is_some() => {
            let message = "a cohort id that flags in PostHog cannot read, insights can; kept";
            notes.unused(&path, message);
        }
        None => notes.block(&path, "not the id of a cohort"),
    }
}

/// From `groups`: `operator` becomes `negation`, as in `legacy_groups_to_filters`.
fn old_cohort_leaf(map: &mut Map<String, Value>, path: &str, notes: &mut Notes) {
    let old_kind = map["type"] != "cohort";
    if old_kind {
        map.insert("type".into(), "cohort".into());
        notes.changed(&join(path, "type"), "every kind of cohort is now `cohort`");
    }
    if map.get("key").is_none_or(|k| k != "id") {
        map.insert("key".into(), "id".into());
        notes.changed(&join(path, "key"), "the key of a cohort condition is `id`");
    }
    if let Some(operator) = map.remove("operator") {
        // Insights ignore it on the old kinds.
        if operator == "not_in" && !old_kind {
            map.insert("negation".into(), true.into());
        }
        notes.changed(
            &join(path, "operator"),
            "written as `negation` inside a cohort",
        );
    }
    let id = match map.get("value") {
        Some(Value::Array(items)) if items.len() == 1 => to_int(&items[0]),
        Some(value) => to_int(value),
        None => None,
    };
    match id {
        Some(id) if map["value"] != id => {
            map.insert("value".into(), id.into());
            notes.changed(&join(path, "value"), "cohort id, now a number");
        }
        Some(_) => {}
        None => notes.block(&join(path, "value"), "not the id of a cohort"),
    }
}

fn behavioral_leaf(map: &mut Map<String, Value>, path: &str, notes: &mut Notes) {
    if map
        .get("value")
        .is_some_and(|v| v == "performed_event_multiple_times")
    {
        // `BEHAVIORAL_VALUE_ALIASES` in `posthog/models/property/property.py`.
        map.insert("value".into(), "performed_event_multiple".into());
        notes.changed(
            &join(path, "value"),
            "another name for `performed_event_multiple`",
        );
    }
    for key in NUMBERS {
        let Some(value) = map.get(*key).filter(|v| !v.is_i64()) else {
            continue;
        };
        match to_int(value) {
            Some(number) => {
                map.insert((*key).into(), number.into());
                notes.changed(
                    &join(path, key),
                    "stored as another type, now a whole number",
                );
            }
            None => notes.block(&join(path, key), "not a whole number"),
        }
    }
    let value = map.get("value").and_then(Value::as_str).unwrap_or_default();
    let Some((name, needs)) = BEHAVIORAL.iter().find(|(name, _)| *name == value) else {
        return notes.block(
            &join(path, "value"),
            format!("{} is not a known behaviour", quoted(value)),
        );
    };
    for key in ["key", "event_type"].iter().chain(*needs) {
        if !map.contains_key(*key) {
            notes.block(&join(path, key), "missing");
        }
    }
    let window = map.contains_key("time_value") && map.contains_key("time_interval");
    if needs.contains(&"time_value") || window || explicit(map) {
        // Has a period.
    } else {
        // PostHog allows this only for its real-time cohorts.
        notes.block(path, format!("`{name}` without a period"));
    }
    if map
        .get("event_type")
        .is_some_and(|t| t != "events" && t != "actions")
    {
        notes.block(&join(path, "event_type"), "neither `events` nor `actions`");
    }
    behavioral_values(map, name, needs, path, notes);
    if let Some(filters) = map.remove("event_filters") {
        let path = join(path, "event_filters");
        if let Some(clean) = super::properties::entity(Some(filters), "event", &path, notes) {
            for (i, filter) in clean.iter().enumerate() {
                event_filter(filter, name, &format!("{path}[{i}]"), notes);
            }
            map.insert("event_filters".into(), clean.into());
        }
    }
}

/// Whether a date stands in place of the period.
fn explicit(map: &Map<String, Value>) -> bool {
    map.get("explicit_datetime").is_some_and(is_truthy)
}

/// What `property_to_expr` and `property_to_typed_property` refuse, and what
/// `parse_properties` would leave out.
fn event_filter(filter: &Value, name: &str, path: &str, notes: &mut Notes) {
    let text = |key: &str| filter[key].as_str().unwrap_or_default();
    let (kind, key, operator) = (text("type"), text("key"), text("operator"));
    if kind == "hogql" {
        return;
    }
    if kind != "event" && kind != "element" {
        return notes.block(path, "only event, element and SQL filters are possible");
    }
    if !enum_values("PropertyOperator").contains(&operator) || operator == "flag_evaluates_to" {
        let message = format!("{} is not possible on an event", quoted(operator));
        notes.block(&join(path, "operator"), message);
    }
    if filter["value"].is_null() && !matches!(operator, "is_set" | "is_not_set") {
        notes.block(&join(path, "value"), "missing");
    }
    if kind != "element" {
        return;
    }
    if name == "performed_event_multiple" {
        notes.block(
            path,
            "filters on elements are not possible for this behaviour",
        );
    }
    match key {
        "href" | "text" | "$el_text" => {}
        "selector" | "tag_name" if matches!(operator, "exact" | "is_not") => {}
        "selector" | "tag_name" => {
            notes.block(
                &join(path, "operator"),
                "only `exact` and `is_not` are possible",
            );
        }
        _ => notes.block(
            &join(path, "key"),
            "not a part of an element that can be compared",
        ),
    }
}

/// What `hogql_cohort_query.py` refuses. Flags do not read these conditions.
fn behavioral_values(
    map: &Map<String, Value>,
    name: &str,
    needs: &[&str],
    path: &str,
    notes: &mut Notes,
) {
    let explicit = explicit(map);
    // `behavioral_date_range`. The other two behaviours do not call it.
    if explicit && !["performed_event_regularly", "restarted_performing_event"].contains(&name) {
        for key in ["explicit_datetime", "explicit_datetime_to"] {
            match map.get(key) {
                Some(Value::String(date)) => check_date(date, &join(path, key), notes),
                Some(_) => notes.block(&join(path, key), "not a date as text"),
                None => {}
            }
        }
    }
    for key in ["time_interval", "seq_time_interval"] {
        let is_read = needs.contains(&key) || (key == "time_interval" && !explicit);
        let known = ["minute", "hour", "day", "week", "month", "year"];
        if let Some(interval) = map.get(key).filter(|_| is_read)
            && !interval.as_str().is_some_and(|i| known.contains(&i))
        {
            notes.block(&join(path, key), "not an interval that PostHog knows");
        }
    }
    for key in NUMBERS {
        let is_read = needs.contains(key) || (*key == "time_value" && !explicit);
        if is_read
            && map
                .get(*key)
                .and_then(Value::as_i64)
                .is_some_and(|n| n <= 0)
        {
            notes.block(&join(path, key), "not above 0");
        }
    }
    let operators = match name {
        // Missing means exactly.
        "performed_event_multiple" => Some((MULTIPLE, true)),
        // `StickinessOperator`
        "performed_event_regularly" => Some((&["gte", "lte", "exact"][..], false)),
        _ => None,
    };
    if let Some((allowed, may_be_missing)) = operators {
        let fits = match map.get("operator") {
            None => may_be_missing,
            Some(o) => o.as_str().is_some_and(|o| allowed.contains(&o)),
        };
        if !fits {
            notes.block(
                &join(path, "operator"),
                "not an operator that this behaviour has",
            );
        }
    }
    for (key, of) in [("key", "event_type"), ("seq_event", "seq_event_type")] {
        let Some(value) = map
            .get(key)
            .filter(|_| key == "key" || needs.contains(&key))
        else {
            continue;
        };
        let fits = match map.get(of).and_then(Value::as_str) {
            Some("actions") => matches!(python_int(value), PythonInt::Is(_)),
            Some("events") => value.is_string(),
            // Reported for `event_type`.
            _ if key == "key" => true,
            _ => false,
        };
        if !fits {
            notes.block(
                &join(path, key),
                "not the event or action that the type says",
            );
        }
    }
    let periods = |key: &str| map.get(key).and_then(Value::as_i64);
    if name == "performed_event_regularly" && periods("min_periods") > periods("total_periods") {
        notes.block(&join(path, "min_periods"), "more than `total_periods`");
    }
}
