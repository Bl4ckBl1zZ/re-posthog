//! Brings a query node to the latest version and says what v1 cannot show.
//! The version steps are those of `schema_migrations` 0001 to 0004.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

use super::Notes;
use super::fields::{free_key, join, to_int};
use super::nodes::{check, enum_values, is_known_kind, quoted};

fn latest_version(kind: &str) -> i64 {
    match kind {
        "TrendsQuery" | "StickinessQuery" => 4,
        "FunnelsQuery" | "RetentionQuery" | "LifecycleQuery" | "CalendarHeatmapQuery" => 2,
        _ => 1,
    }
}

/// Upgrades each node at any depth, since queries hold other queries.
pub fn upgrade(node: &mut Value, path: &str, notes: &mut Notes) {
    match node {
        Value::Array(items) => {
            for (i, item) in items.iter_mut().enumerate() {
                upgrade(item, &format!("{path}[{i}]"), notes);
            }
        }
        Value::Object(map) => {
            upgrade_one(map, path, notes);
            let keys: Vec<_> = map.keys().cloned().collect();
            for (key, value) in map.iter_mut() {
                upgrade(value, &free_key(path, &keys, key), notes);
            }
        }
        _ => {}
    }
}

fn upgrade_one(query: &mut Map<String, Value>, path: &str, notes: &mut Notes) {
    let kind = query
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let latest = latest_version(&kind);
    if latest == 1 {
        return;
    }
    // Missing, null and 0 all mean 1.
    let version = query
        .get("version")
        .and_then(to_int)
        .filter(|v| *v > 0)
        .unwrap_or(1);
    if version > latest {
        let message = format!("version {version} is newer than {latest}, the last one we know");
        return notes.block(&join(path, "version"), message);
    }
    if version == latest {
        return;
    }
    for step in version..latest {
        match (kind.as_str(), step) {
            ("RetentionQuery", 1) => mean_retention(query),
            ("TrendsQuery" | "StickinessQuery", 1) => hidden_series(query, path, notes),
            ("TrendsQuery" | "StickinessQuery", 2) => merge_compared(query, path, notes),
            _ => add_kinds(query, &kind),
        }
    }
    query.insert("version".into(), latest.into());
    notes.changed(
        &join(path, "version"),
        format!("upgraded from version {version} to {latest}"),
    );
}

/// Python's idea of a true value, which 0001 uses.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        other => !super::fields::is_blank(other),
    }
}

fn mean_retention(query: &mut Map<String, Value>) {
    if let Some(Value::Object(filter)) = query.get_mut("retentionFilter")
        && let Some(show) = filter.remove("showMean")
        && !filter.contains_key("meanRetentionCalculation")
    {
        let mode = if truthy(&show) { "simple" } else { "none" };
        filter.insert("meanRetentionCalculation".into(), mode.into());
    }
}

fn series_filter(query: &mut Map<String, Value>) -> Option<&mut Map<String, Value>> {
    let key = match query.get("kind")?.as_str()? {
        "TrendsQuery" => "trendsFilter",
        "StickinessQuery" => "stickinessFilter",
        _ => return None,
    };
    query.get_mut(key)?.as_object_mut()
}

fn has_breakdown(query: &Map<String, Value>) -> bool {
    let Some(filter) = query.get("breakdownFilter") else {
        return false;
    };
    let set = |key: &str| filter.get(key).is_some_and(truthy);
    (set("breakdown_type") && set("breakdown"))
        || filter["breakdowns"]
            .as_array()
            .is_some_and(|b| !b.is_empty())
}

fn has_compare(query: &Map<String, Value>) -> bool {
    query
        .get("compareFilter")
        .is_some_and(|c| c["compare"] == true)
}

/// 0002: `hiddenLegendIndexes` becomes `hidden` in `resultCustomizations`.
fn hidden_series(query: &mut Map<String, Value>, path: &str, notes: &mut Notes) {
    let one_result_per_series = !has_breakdown(query) && !has_compare(query);
    let Some(filter) = series_filter(query) else {
        return;
    };
    let hidden = match filter.get("hiddenLegendIndexes") {
        Some(Value::Array(items)) if !items.is_empty() => items.clone(),
        _ => return,
    };
    let mut styles = match filter.get("resultCustomizations") {
        Some(Value::Object(styles)) => styles.clone(),
        _ => Map::new(),
    };
    let by = filter.get("resultCustomizationBy").and_then(Value::as_str);
    let styled_by_value =
        by.is_none_or(|by| by == "value") && styles.values().any(|s| s["assignmentBy"] == "value");
    filter.remove("hiddenLegendIndexes");
    if styled_by_value && !one_result_per_series {
        let path = join(path, "hiddenLegendIndexes");
        return notes.lossy(
            &path,
            "hidden series are shown again, as in PostHog's own upgrade",
        );
    }
    let mode = if styled_by_value { "value" } else { "position" };
    for index in hidden.iter().filter_map(to_int) {
        let key = if styled_by_value {
            format!("{{\"series\":{index}}}")
        } else {
            index.to_string()
        };
        let style = styles
            .entry(key)
            .or_insert_with(|| json!({"assignmentBy": mode}));
        if let Value::Object(style) = style {
            style.insert("hidden".into(), true.into());
        }
    }
    filter.insert("resultCustomizationBy".into(), mode.into());
    filter.insert("resultCustomizations".into(), styles.into());
}

/// 0003: the current and the previous period of a series share one style.
fn merge_compared(query: &mut Map<String, Value>, path: &str, notes: &mut Notes) {
    let compare = has_compare(query);
    let breakdown = has_breakdown(query);
    let series = query
        .get("series")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let Some(filter) = series_filter(query) else {
        return;
    };
    let Some(Value::Object(styles)) = filter.get("resultCustomizations") else {
        return;
    };
    let merged = if filter
        .get("resultCustomizationBy")
        .is_some_and(|by| by == "position")
    {
        if !compare || breakdown {
            return;
        }
        let count = |key: &str| {
            filter
                .get(key)
                .and_then(Value::as_array)
                .map(Vec::len)
                .filter(|n| *n > 0)
        };
        let results = count("formulaNodes")
            .or_else(|| count("formulas"))
            .or_else(|| filter.get("formula").filter(|f| truthy(f)).map(|_| 1))
            .unwrap_or(series);
        if results == 0 {
            return;
        }
        merge_by_position(styles, results)
    } else {
        merge_by_value(styles, compare)
    };
    if merged.len() < styles.len() {
        let path = join(path, "resultCustomizations");
        notes.lossy(&path, "both periods of a comparison share one style now");
    }
    filter.insert("resultCustomizations".into(), merged.into());
}

fn merge_by_position(styles: &Map<String, Value>, results: usize) -> Map<String, Value> {
    let position = |key: &str| key.trim().parse::<usize>().ok().filter(|p| *p >= results);
    let mut merged: Map<_, _> = styles
        .iter()
        .filter(|(key, _)| position(key).is_none())
        .map(|(key, style)| (key.clone(), style.clone()))
        .collect();
    // In order of position, so that the result does not depend on the order of keys.
    let shifted: BTreeMap<_, _> = styles
        .iter()
        .filter_map(|(key, style)| Some((position(key)?, style)))
        .collect();
    for (position, style) in shifted {
        merged
            .entry((position - results).to_string())
            .or_insert_with(|| style.clone());
    }
    merged
}

fn merge_by_value(styles: &Map<String, Value>, compare: bool) -> Map<String, Value> {
    let mut merged = Map::new();
    let mut current = Vec::new();
    for (key, style) in styles {
        match split_label(key) {
            None => {
                merged.insert(key.clone(), style.clone());
            }
            Some((label, base)) if label == "current" => current.push((base, style.clone())),
            Some(_) => {}
        }
    }
    for (base, style) in current {
        if compare || !merged.contains_key(&base) {
            merged.insert(base, style);
        }
    }
    merged
}

/// Takes `compare_label` out of a key like `{"series":0,"compare_label":"current"}`.
/// The rest must stay the same byte by byte, so the order of its keys is kept.
fn split_label(key: &str) -> Option<(String, String)> {
    struct Parts;
    impl<'de> Visitor<'de> for Parts {
        type Value = Vec<(String, Box<RawValue>)>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("an object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut parts = Vec::new();
            while let Some(part) = map.next_entry()? {
                parts.push(part);
            }
            Ok(parts)
        }
    }
    let mut reader = serde_json::Deserializer::from_str(key);
    let parts = reader.deserialize_map(Parts).ok()?;
    reader.end().ok()?;
    let label = parts
        .iter()
        .find(|(name, _)| name == "compare_label")?
        .1
        .get();
    let label = serde_json::from_str::<String>(label).unwrap_or_default();
    let rest: Vec<_> = parts
        .iter()
        .filter(|(name, _)| name != "compare_label")
        .map(|(name, value)| format!("{}:{}", Value::from(name.as_str()), value.get()))
        .collect();
    Some((label, format!("{{{}}}", rest.join(","))))
}

/// 0004: series and exclusions get the `kind` that PostHog had guessed from their keys.
fn add_kinds(query: &mut Map<String, Value>, query_kind: &str) {
    let warehouse = match query_kind {
        "FunnelsQuery" => "FunnelsDataWarehouseNode",
        "LifecycleQuery" => "LifecycleDataWarehouseNode",
        _ => "DataWarehouseNode",
    };
    let groups = matches!(query_kind, "TrendsQuery" | "FunnelsQuery");
    if let Some(Value::Array(series)) = query.get_mut("series") {
        for item in series {
            add_kind(item, Some(warehouse), groups);
        }
    }
    if query_kind == "FunnelsQuery"
        && let Some(filter) = query.get_mut("funnelsFilter")
        && let Some(Value::Array(exclusions)) = filter.get_mut("exclusions")
    {
        for item in exclusions {
            add_kind(item, None, false);
        }
    }
}

fn add_kind(item: &mut Value, warehouse: Option<&str>, groups: bool) {
    let Value::Object(item) = item else {
        return;
    };
    if item.contains_key("kind") {
        return;
    }
    let kind = match warehouse {
        Some(kind) if item.contains_key("table_name") => kind,
        _ if groups && item.contains_key("nodes") => "GroupNode",
        _ if item.contains_key("id") && !item.contains_key("event") => "ActionsNode",
        _ => "EventsNode",
    };
    item.insert("kind".into(), kind.into());
}

/// Checks an upgraded query and says what v1 cannot show. The JSON stays as it is,
/// apart from property filters and numbers stored as text.
/// `cleaned` says that the property filters are in the current form already.
pub fn inspect(query: &mut Value, path: &str, cleaned: bool, notes: &mut Notes) {
    let kind = query["kind"].as_str().unwrap_or_default().to_owned();
    match kind.as_str() {
        "InsightVizNode" | "DataVisualizationNode" | "DataTableNode" | "BIVisualizationNode" => {
            if !query["source"].is_object() {
                return notes.fail(&join(path, "source"), "the query is missing");
            }
            let mut source = query["source"].take();
            inspect(&mut source, &join(path, "source"), cleaned, notes);
            // The source has been checked, so an accepted one stands in for it.
            query["source"] = json!({"kind": "HogQLQuery", "query": ""});
            if kind == "InsightVizNode" {
                query["source"] = json!({"kind": "TrendsQuery", "series": []});
            }
            if kind == "BIVisualizationNode" {
                notes.block(
                    &join(path, "kind"),
                    "`BIVisualizationNode` cannot be displayed yet",
                );
            } else {
                check(query, &kind, path, cleaned, notes);
            }
            query["source"] = source;
        }
        "TrendsQuery" | "FunnelsQuery" | "RetentionQuery" | "PathsQuery" | "HogQLQuery"
        | "StickinessQuery" | "LifecycleQuery" => {
            if kind == "TrendsQuery"
                && let Some(series) = query.get_mut("series")
            {
                plain_counts(series, &join(path, "series"), notes);
            }
            other_spellings(query, &kind, path, notes);
            check(query, &kind, path, cleaned, notes);
            unsupported_parts(query, &kind, path, notes);
        }
        "" => notes.fail(&join(path, "kind"), "a query without a kind"),
        _ if is_known_kind(&kind) => {
            notes.block(
                &join(path, "kind"),
                format!("`{kind}` cannot be displayed yet"),
            );
        }
        _ => {
            let message = format!("{} is not a kind of query that we know", quoted(&kind));
            notes.block(&join(path, "kind"), message);
        }
    }
}

/// Forms that PostHog refuses and that can mean only one thing. Programs that write queries
/// make them, and here they work.
fn other_spellings(query: &mut Value, kind: &str, path: &str, notes: &mut Notes) {
    let (filter, definition) = match kind {
        "RetentionQuery" => ("retentionFilter", "RetentionFilter"),
        "PathsQuery" => ("pathsFilter", "PathsFilter"),
        _ => return,
    };
    let path = join(path, filter);
    if query[filter].is_null() {
        query[filter] = json!({});
        notes.changed(&path, "missing, the usual settings");
    }
    let Value::Object(map) = &mut query[filter] else {
        return;
    };
    let known = &super::nodes::definition(definition)["properties"];
    let keys: Vec<String> = map.keys().cloned().collect();
    for key in keys {
        let name = super::nodes::camel(&key);
        if name == key || !known[&key].is_null() || known[&name].is_null() {
            continue;
        }
        let Some(value) = map.remove(&key) else {
            continue;
        };
        let message = match map.contains_key(&name) {
            true => format!("the old name of `{name}`, which is there too and decides"),
            false => format!("the old name of `{name}`"),
        };
        notes.changed(&join(&path, &key), message);
        map.entry(name).or_insert(value);
    }
    for key in ["targetEntity", "returningEntity"] {
        let Some(Value::Object(entity)) = map.get_mut(key) else {
            continue;
        };
        let kind = entity.get("kind").and_then(Value::as_str);
        let (kind, id) = match kind {
            Some("EventsNode") => ("events", "event"),
            Some("ActionsNode") => ("actions", "id"),
            _ => continue,
        };
        if entity.contains_key("type") {
            continue;
        }
        let path = join(&path, key);
        entity.remove("kind");
        entity.insert("type".into(), kind.into());
        if let Some(id) = entity.remove(id) {
            entity.insert("id".into(), id);
        }
        if entity.remove("math").is_some() {
            notes.changed(&join(&path, "math"), "left out, retention has none");
        }
        notes.changed(&path, "a series, now the form of retention");
    }
}

fn plain_counts(series: &mut Value, path: &str, notes: &mut Notes) {
    for (i, node) in series.as_array_mut().into_iter().flatten().enumerate() {
        let path = format!("{path}[{i}]");
        if let Value::Object(node) = node {
            plain_count(node, &join(&path, "math"), notes);
            if let Some(nodes) = node.get_mut("nodes") {
                plain_counts(nodes, &join(&path, "nodes"), notes);
            }
        }
    }
}

/// `select_aggregation` in `trends/aggregation_operations.py` counts events if the
/// calculation lacks what it needs. `path` is that of `math`.
pub fn plain_count(node: &mut Map<String, Value>, path: &str, notes: &mut Notes) {
    let math = node.get("math").and_then(Value::as_str).unwrap_or_default();
    let needs = match math {
        m if enum_values("PropertyMathType").contains(&m) => "math_property",
        "hogql" => "math_hogql",
        "unique_group" => "math_group_type_index",
        _ => return,
    };
    match node.get(needs) {
        None | Some(Value::Null) => {
            node.remove("math");
            let message = format!("without `{needs}`, so events are counted, as in PostHog");
            notes.lossy(path, message);
        }
        // `_get_math_chain`
        Some(value) if needs == "math_property" && value == "" => {
            notes.block(path, "an empty `math_property`, which PostHog refuses");
        }
        Some(_) => {}
    }
}

fn unsupported_parts(query: &Value, kind: &str, path: &str, notes: &mut Notes) {
    for key in ["series", "funnelPathsFilter"] {
        warehouse_nodes(&query[key], &join(path, key), notes);
    }
    for key in ["targetEntity", "returningEntity"] {
        if query["retentionFilter"][key]["type"] == "data_warehouse" {
            let path = format!("{}.{key}", join(path, "retentionFilter"));
            notes.block(&path, "data warehouse tables are not supported");
        }
    }
    if kind == "HogQLQuery" {
        if !super::fields::is_blank(&query["connectionId"])
            || query["executionTarget"] == "managed_trino"
        {
            notes.block(&join(path, "connectionId"), "runs on another database");
        }
        if query["sendRawQuery"] == true {
            notes.block(&join(path, "sendRawQuery"), "raw SQL is not supported");
        }
    }
}

fn warehouse_nodes(node: &Value, path: &str, notes: &mut Notes) {
    match node {
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                warehouse_nodes(item, &format!("{path}[{i}]"), notes);
            }
        }
        Value::Object(map) => {
            if node["kind"]
                .as_str()
                .is_some_and(|k| k.ends_with("DataWarehouseNode"))
            {
                notes.block(path, "data warehouse tables are not supported");
            }
            for key in ["nodes", "series", "funnelSource"] {
                if let Some(inner) = map.get(key) {
                    warehouse_nodes(inner, &join(path, key), notes);
                }
            }
        }
        _ => {}
    }
}
