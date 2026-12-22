//! Pairs of old and new form from PostHog's own tests.

use std::collections::{BTreeMap, BTreeSet};

use app_migrate::convert::{Outcome, convert_insight};
use serde_json::{Map, Value, json};

use crate::load;
use crate::schema::{SCHEMA, errors};

/// Values that mean the same as a missing key: the defaults in PostHog's schema.
fn defaults() -> BTreeMap<String, Vec<Value>> {
    let mut found: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for definition in SCHEMA["definitions"].as_object().unwrap().values() {
        for (key, schema) in definition["properties"].as_object().into_iter().flatten() {
            if let Some(default) = schema.get("default")
                && key != "operator"
            {
                found.entry(key.clone()).or_default().push(default.clone());
            }
        }
    }
    // Only the Python models have this one.
    found.insert("yAxisScaleType".into(), vec!["linear".into()]);
    found
}

/// Takes out what means nothing, so that only real differences are left.
fn essence(value: &Value, defaults: &BTreeMap<String, Vec<Value>>, stickiness: bool) -> Value {
    match value {
        Value::Array(items) => items
            .iter()
            .map(|v| essence(v, defaults, stickiness))
            .collect(),
        Value::Object(map) => {
            let stickiness = stickiness || map.get("kind").is_some_and(|k| k == "StickinessQuery");
            let mut result = Map::new();
            for (key, value) in map {
                let inner = essence(value, defaults, stickiness);
                let math = if stickiness { "dau" } else { "total" };
                let own_name = || {
                    let event = map.get("event").filter(|e| !e.is_null());
                    map.get("kind").is_some_and(|k| k == "EventsNode")
                        && (Some(value) == event || (event.is_none() && value == "All events"))
                };
                let empty = inner.is_null() || inner == json!({}) || inner == json!([]);
                let default = defaults.get(key).is_some_and(|d| d.contains(value));
                if !(empty
                    || default
                    || key == "version"
                    || (key == "math" && value == math)
                    || (key == "name" && own_name()))
                {
                    result.insert(key.clone(), inner);
                }
            }
            result.into()
        }
        // The Python models write 5 as 5.0.
        Value::Number(n) if n.is_f64() && n.as_f64().unwrap().fract() == 0.0 => {
            (n.as_f64().unwrap() as i64).into()
        }
        other => other.clone(),
    }
}

/// Where we differ from PostHog's converter on purpose, by name of the test.
const DIFFERENT: &[(&str, &str)] = &[(
    "test_base_insights[21]",
    "a cohort filter with `exact` is `in`",
)];

#[test]
fn python_converter() {
    let defaults = defaults();
    let pairs = load(include_str!("oracle/filter_to_query.json"));
    assert_eq!(pairs.len(), 83);
    let mut different = BTreeSet::new();
    for pair in &pairs {
        let name = pair["name"].as_str().unwrap();
        let ours = convert_insight(None, Some(&pair["filters"]));
        if pair["filters"] == json!({}) {
            // PostHog's converter gave an empty trend; the migration skipped such rows.
            assert_eq!(ours.outcome, Outcome::Failed);
            continue;
        }
        let ours = essence(&ours.value["source"], &defaults, false);
        let theirs = essence(&pair["query"], &defaults, false);
        if ours != theirs {
            different.insert(name);
            if !DIFFERENT.iter().any(|(n, _)| *n == name) {
                eprintln!("{name}\n  ours   {ours}\n  theirs {theirs}");
            }
        }
    }
    let expected: BTreeSet<_> = DIFFERENT.iter().map(|(name, _)| *name).collect();
    assert_eq!(different, expected);
}

#[test]
fn typescript_converter() {
    let defaults = defaults();
    let pairs = load(include_str!("oracle/filters_to_query_node.json"));
    assert_eq!(pairs.len(), 32);
    let mut different = Vec::new();
    for pair in &pairs {
        let ours = convert_insight(None, Some(&pair["filters"]));
        // Their result is a query of version 1, so both sides get the same upgrade.
        let mut theirs = pair["query"].clone();
        if theirs["funnelsFilter"]["binCount"] == "auto" {
            // Not in the schema any more; missing means automatic.
            theirs["funnelsFilter"]
                .as_object_mut()
                .unwrap()
                .remove("binCount");
        }
        let theirs = convert_insight(Some(&theirs), None);
        let ours = essence(&ours.value, &defaults, false);
        let theirs = essence(&theirs.value, &defaults, false);
        if ours != theirs {
            different.push(format!(
                "{}\n  ours   {ours}\n  theirs {theirs}",
                pair["name"]
            ));
        }
    }
    assert!(different.is_empty(), "{}", different.join("\n"));
}

#[test]
fn upgrades_of_query_versions() {
    let pairs = load(include_str!("oracle/reference_tests.json"));
    let mut count = 0;
    for pair in pairs
        .iter()
        .filter(|p| p["fn"].as_str().unwrap().starts_with('0'))
    {
        let step: i64 = pair["fn"].as_str().unwrap().parse().unwrap();
        let kind = pair["input"]["kind"].as_str().unwrap();
        let two_or_more = matches!(kind, "TrendsQuery" | "StickinessQuery");
        // Our upgrade runs every step. Start at the one under test, then give the
        // expected result the steps after it as well.
        let (from, to) = match step {
            // A kind without versions: nothing may change.
            _ if kind.starts_with("Not") => (1, 1),
            1 | 2 => (1, 2),
            3 => (2, 3),
            _ if two_or_more => (3, 4),
            _ => (1, 2),
        };
        let at = |query: &Value, version: i64| {
            let mut query = query.clone();
            query["version"] = version.into();
            convert_insight(
                Some(&json!({"kind": "DataTableNode", "source": query})),
                None,
            )
        };
        let ours = at(&pair["input"], from).value["source"].take();
        let theirs = at(&pair["expected"], to).value["source"].take();
        assert_eq!(ours, theirs, "{}", pair["test"]);
        if to == 4 || kind == "RetentionQuery" || step == 4 {
            // The last step: compare without any help from our own code.
            let mut plain = pair["expected"].clone();
            plain["version"] = ours["version"].clone();
            let strip = |v: &Value| essence(v, &BTreeMap::new(), false);
            assert_eq!(strip(&ours), strip(&plain), "{}", pair["test"]);
        }
        count += 1;
    }
    assert_eq!(count, 68);
}

#[test]
fn clean_properties() {
    let pairs = load(include_str!("oracle/reference_tests.json"));
    let mut count = 0;
    for pair in &pairs {
        let (filters, place) = match pair["fn"].as_str().unwrap() {
            "global" => (
                json!({"insight": "TRENDS", "properties": pair["input"]}),
                "/source/properties",
            ),
            "entity" => (
                json!({"events": [{"id": "a", "properties": pair["input"]}]}),
                "/source/series/0/properties",
            ),
            _ => continue,
        };
        let ours = convert_insight(None, Some(&filters));
        let found = ours.value.pointer(place).cloned().unwrap_or_default();
        assert_eq!(found, pair["expected"], "{}", pair["test"]);
        count += 1;
    }
    assert_eq!(count, 10);
}

#[test]
fn converted_pairs_fit_the_schema() {
    let python = load(include_str!("oracle/filter_to_query.json"));
    let typescript = load(include_str!("oracle/filters_to_query_node.json"));
    let mut ready = 0;
    for pair in python.iter().chain(&typescript) {
        let ours = convert_insight(None, Some(&pair["filters"]));
        if ours.outcome == Outcome::Failed {
            continue;
        }
        assert_eq!(
            errors(&ours.value, "InsightVizNode"),
            Vec::<String>::new(),
            "{}",
            pair["name"]
        );
        ready += usize::from(ours.outcome == Outcome::Ready);
    }
    println!("{ready} of {} are ready", python.len() + typescript.len());
}
