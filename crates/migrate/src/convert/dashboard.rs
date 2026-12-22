//! `posthog_dashboard.filters` and `posthog_dashboardtile.filters_overrides`.
//! Rules: `posthog/hogql_queries/apply_dashboard_filters.py`.

use serde_json::{Map, Value};

use super::fields::{is_blank, to_bool, unpack_noted};
use super::nodes::check;
use super::properties::{clean_list, flatten_and, is_group};
use super::{Conversion, Notes, deep_failure, too_deep};

/// Names that `dashboard.filters` has only in the camel case or snake case form.
const RENAMED: &[(&str, &str)] = &[
    ("filter_test_accounts", "filterTestAccounts"),
    ("explicit_date", "explicitDate"),
    ("breakdownFilter", "breakdown_filter"),
    ("compare_filter", "compareFilter"),
];

pub fn convert_dashboard_filters(filters: &Value) -> Conversion {
    convert(filters, "DashboardFilter")
}

/// A tile has the same filters as a dashboard, and `ignoreDashboardFilters`.
pub fn convert_tile_overrides(overrides: &Value) -> Conversion {
    convert(overrides, "TileFilters")
}

fn convert(stored: &Value, definition: &str) -> Conversion {
    if too_deep(stored) {
        return deep_failure();
    }
    let mut notes = Notes::default();
    let original = || stored.clone();
    let mut map = match unpack_noted(stored.clone(), "", &mut notes) {
        Value::Object(map) => map,
        // Both columns can be null, which means no filters.
        blank if is_blank(&blank) => Map::new(),
        _ => {
            notes.fail("", "not an object");
            return notes.finish(Value::Null, original);
        }
    };
    for (old, new) in RENAMED {
        if let Some(value) = map.remove(*old) {
            // No proof: the legacy insight names, seen on neither dashboard nor tile.
            if map.contains_key(*new) {
                notes.changed(old, format!("left out, `{new}` decides"));
            } else {
                notes.changed(old, format!("now called `{new}`"));
                map.insert((*new).into(), value);
            }
        }
    }
    if definition == "DashboardFilter"
        && let Some(value) = map.remove("ignoreDashboardFilters")
        && to_bool(&value) != Some(false)
    {
        notes.changed(
            "ignoreDashboardFilters",
            "left out, only a tile can have this",
        );
    }
    if let Some(properties) = map.remove("properties") {
        let clean = properties_list(properties, &mut notes);
        if !is_blank(&clean) {
            map.insert("properties".into(), clean);
        }
    }
    // Three states: missing, on, off. Null is the same as missing.
    map.retain(|_, v| !v.is_null());
    let mut value = Value::Object(map);
    check(&mut value, definition, "", true, &mut notes);
    if !is_blank(&value["metricVariables"]) {
        notes.unused("metricVariables", "metrics are not supported");
    }
    notes.finish(value, original)
}

/// Dashboards have a plain list, joined with AND (`flatten_property_leaves`).
fn properties_list(raw: Value, notes: &mut Notes) -> Value {
    let path = "properties";
    let items = match unpack_noted(raw, path, notes) {
        Value::Array(items) => items,
        group @ Value::Object(_) if is_group(&group) => {
            notes.changed(path, "group form, now a list");
            vec![group]
        }
        Value::Object(map) if !map.is_empty() => {
            return super::properties::entity(Some(map.into()), "event", path, notes).into();
        }
        blank if is_blank(&blank) => return Value::Null,
        other => {
            notes.block(path, "filters that cannot be read");
            return other;
        }
    };
    let mut leaves = Vec::new();
    for item in items {
        if is_group(&item) {
            notes.changed(path, "group form, now a list");
        }
        if !flatten_and(item, &mut leaves) {
            notes.block(path, "dashboard filters joined with OR are not possible");
        }
    }
    clean_list(leaves, "event", path, notes).into()
}
