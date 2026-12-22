//! A second, strict reader of PostHog's schema, written apart from the one in
//! `convert/nodes.rs`. An unknown keyword is an error, so nothing is skipped.

use std::sync::LazyLock;

use serde_json::Value;

pub static SCHEMA: LazyLock<Value> = LazyLock::new(|| {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/convert/posthog-query-schema.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
});

pub fn errors(value: &Value, definition: &str) -> Vec<String> {
    let mut found = Vec::new();
    check(
        value,
        &SCHEMA["definitions"][definition],
        definition,
        &mut found,
    );
    found
}

fn check(value: &Value, schema: &Value, path: &str, found: &mut Vec<String>) {
    let rules = schema
        .as_object()
        .unwrap_or_else(|| panic!("no schema at {path}"));
    for (keyword, rule) in rules {
        let ok = match keyword.as_str() {
            "default" | "discriminator" | "propertyNames" => true,
            "$ref" => {
                let name = rule
                    .as_str()
                    .unwrap()
                    .strip_prefix("#/definitions/")
                    .unwrap();
                check(value, &SCHEMA["definitions"][name], path, found);
                true
            }
            "anyOf" | "oneOf" => rule.as_array().unwrap().iter().any(|option| {
                let mut inner = Vec::new();
                check(value, option, path, &mut inner);
                inner.is_empty()
            }),
            "type" => match rule {
                Value::String(name) => has_type(value, name),
                names => names
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|n| has_type(value, n.as_str().unwrap())),
            },
            "const" => value == rule,
            "enum" => rule.as_array().unwrap().contains(value),
            "minimum" => value.as_f64().is_none_or(|n| n >= rule.as_f64().unwrap()),
            "minItems" => value
                .as_array()
                .is_none_or(|a| a.len() as u64 >= rule.as_u64().unwrap()),
            "maxItems" => value
                .as_array()
                .is_none_or(|a| a.len() as u64 <= rule.as_u64().unwrap()),
            "items" => {
                for (i, item) in value.as_array().into_iter().flatten().enumerate() {
                    check(item, rule, &format!("{path}[{i}]"), found);
                }
                true
            }
            "required" => rule
                .as_array()
                .unwrap()
                .iter()
                .all(|key| value.get(key.as_str().unwrap()).is_some()),
            "properties" => {
                for (key, of) in rule.as_object().unwrap() {
                    // PostHog's Python models take null for every optional field.
                    if let Some(inner) = value.get(key).filter(|v| !v.is_null()) {
                        check(inner, of, &format!("{path}.{key}"), found);
                    }
                }
                true
            }
            "additionalProperties" => {
                let known = rules.get("properties");
                for (key, inner) in value.as_object().into_iter().flatten() {
                    if known.is_some_and(|k| k.get(key).is_some()) {
                        continue;
                    }
                    if rule == false {
                        found.push(format!("{path}.{key}: unknown key"));
                    } else {
                        check(inner, rule, &format!("{path}.{key}"), found);
                    }
                }
                true
            }
            other => panic!("keyword {other} is not supported here"),
        };
        if !ok {
            found.push(format!("{path}: {keyword}"));
        }
    }
}

fn has_type(value: &Value, name: &str) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        other => panic!("type {other}"),
    }
}

#[test]
fn finds_mistakes() {
    use serde_json::json;
    let good = json!({"kind": "TrendsQuery", "series": [{"kind": "EventsNode", "event": null}]});
    assert_eq!(errors(&good, "TrendsQuery"), Vec::<String>::new());
    for bad in [
        json!({"kind": "TrendsQuery"}),
        json!({"kind": "TrendsQuery", "series": [{"kind": "EventsNode", "math": "nope"}]}),
        json!({"kind": "TrendsQuery", "series": [], "what": 1}),
        json!({"kind": "TrendsQuery", "series": [], "properties": [{"type": "cohort", "key": "id", "operator": "in", "value": "3"}]}),
        json!({"kind": "TrendsQuery", "series": [], "aggregation_group_type_index": "1"}),
    ] {
        assert_ne!(errors(&bad, "TrendsQuery"), Vec::<String>::new(), "{bad}");
    }
}
