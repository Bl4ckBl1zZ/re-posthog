//! Looks of insights that are lost are named, and do not make the results doubtful.

use app_migrate::convert::{Outcome, convert_insight};
use serde_json::{Value, json};

use crate::schema::SCHEMA;

fn keys(query: &Value) -> Vec<String> {
    let result = convert_insight(Some(query), None);
    assert_eq!(result.outcome, Outcome::Ready, "{:?}", result.notes);
    assert!(result.lost.is_empty());
    result.looks.into_iter().map(|look| look.key).collect()
}

fn trends(filter: Value) -> Value {
    json!({"kind": "InsightVizNode", "source": {"kind": "TrendsQuery", "version": 4,
        "series": [{"kind": "EventsNode", "event": "order"}], "trendsFilter": filter}})
}

fn sql(display: &str, chart: Value, table: Value) -> Value {
    json!({"kind": "DataVisualizationNode", "display": display,
        "source": {"kind": "HogQLQuery", "query": "SELECT 1"},
        "chartSettings": chart, "tableSettings": table})
}

fn list() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../web/src/features/insights/lost-looks.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Nothing here names a look, so that whoever builds one only deletes its line in the list.
#[test]
fn every_look_of_the_list_is_found() {
    for (owner, looks) in list().as_object().unwrap() {
        for (key, look) in looks.as_object().unwrap() {
            let schema = &SCHEMA["definitions"][owner]["properties"][key];
            let name = format!("{owner}.{key}");
            let found = |value: Value, is_used: bool| {
                let mut object = json!({key: value});
                if let (Some(other), true) = (look["only_with"].as_str(), is_used) {
                    object[other] = json!(true);
                }
                keys(&around(owner, object)).contains(&name)
            };
            let same = look["same"].as_array();
            let value = example(schema, same);
            assert!(found(value.clone(), true), "{name}");
            assert_eq!(found(value, false), look["only_with"].is_null(), "{name}");
            // What PostHog does without the key.
            assert!(!found(Value::Null, true), "{name}");
            for value in same.into_iter().flatten() {
                assert!(!found(value.clone(), true), "{name}: {value}");
            }
        }
    }
}

#[test]
fn a_lost_look_has_words_and_stays_in_the_query() {
    let looks = json!({"pinnedColumns": ["n"]});
    let query = sql("ActionsTable", json!({}), looks.clone());
    let result = convert_insight(Some(&query), None);
    assert_eq!(result.value["tableSettings"], looks);
    let names: Vec<_> = result.looks.iter().map(|look| look.what).collect();
    assert_eq!(names, ["columns that stay in view"]);
}

/// SQL charts draw any colour, trends only those of our palette.
#[test]
fn a_colour_of_ones_own_is_lost_in_trends_only() {
    let own =
        json!({"resultCustomizations": {"a": {"assignmentBy": "value", "customColor": "#fff"}}});
    assert_eq!(
        keys(&trends(own.clone())),
        ["ResultCustomizationByValue.customColor"]
    );
    let query = sql("ActionsLineGraph", own, json!({}));
    assert_eq!(keys(&query), Vec::<String>::new());
}

#[test]
fn also_in_the_old_filter_format() {
    let old = json!({"insight": "TRENDS", "events": [{"id": "order", "type": "events", "order": 0}],
        "show_labels_on_series": true});
    let result = convert_insight(None, Some(&old));
    let keys: Vec<_> = result.looks.iter().map(|look| look.key.as_str()).collect();
    assert_eq!(keys, ["TrendsFilter.showLabelsOnSeries"]);
}

/// A value of the schema that is none of `same`.
fn example(schema: &Value, same: Option<&Vec<Value>>) -> Value {
    let empty = Vec::new();
    let same = same.unwrap_or(&empty);
    if let Some(name) = schema["$ref"].as_str() {
        let name = name.trim_start_matches("#/definitions/");
        return example(&SCHEMA["definitions"][name], Some(same));
    }
    if let Some(options) = schema["anyOf"].as_array() {
        return example(&options[0], Some(same));
    }
    if let Some(allowed) = schema["enum"].as_array() {
        return allowed
            .iter()
            .find(|one| !same.contains(one))
            .unwrap()
            .clone();
    }
    let kind = schema["type"].as_str().or(schema["type"][0].as_str());
    // Without a type, anything fits.
    match kind.unwrap_or("integer") {
        "boolean" => json!(!same.contains(&json!(true))),
        "number" | "integer" => json!(7),
        "string" => json!("x"),
        "array" => json!([example(&schema["items"], None)]),
        "object" => {
            if let Some(of) = schema
                .get("additionalProperties")
                .filter(|of| of.is_object())
            {
                return json!({"a": example(of, None)});
            }
            let all = schema["properties"].as_object().unwrap();
            let all = all.iter().map(|(key, of)| (key.clone(), example(of, None)));
            Value::Object(all.collect())
        }
        other => panic!("{other}"),
    }
}

fn around(owner: &str, object: Value) -> Value {
    let chart = |key: &str| sql("ActionsLineGraph", json!({key: object}), json!({}));
    let source =
        |kind: &str| json!({"kind": kind, "series": [{"kind": "EventsNode", "event": "a"}]});
    let mut query = match owner {
        "ChartSettings" => return sql("ActionsLineGraph", object, json!({})),
        "TableSettings" => return sql("ActionsTable", json!({}), object),
        "HeatmapSettings" => return chart("heatmap"),
        "ChartSettingsDisplay" => {
            let key = owner.trim_start_matches("ChartSettings").to_lowercase();
            let axis = json!([{"column": "n", "settings": {key: object}}]);
            return sql("ActionsLineGraph", json!({"yAxis": axis}), json!({}));
        }
        "DataVisualizationNode" => {
            let mut query = sql("", json!({}), json!({}));
            query["display"] = object["display"].clone();
            return query;
        }
        "GoalLine" => {
            let mut line = json!({"label": "a", "value": 1});
            line.as_object_mut()
                .unwrap()
                .extend(object.as_object().unwrap().clone());
            return trends(json!({"goalLines": [line]}));
        }
        "ResultCustomizationByValue" => {
            let mut one = json!({"assignmentBy": "value"});
            one.as_object_mut()
                .unwrap()
                .extend(object.as_object().unwrap().clone());
            return trends(json!({"resultCustomizations": {"a": one}}));
        }
        _ => source(&owner.replace("Filter", "Query")),
    };
    if owner == "RetentionFilter" || owner == "RetentionQuery" {
        query = json!({"kind": "RetentionQuery"});
    }
    if owner == "PathsFilter" || owner == "PathsQuery" {
        query = json!({"kind": "PathsQuery", "pathsFilter": {}});
    }
    if let Some(kind) = owner.strip_suffix("Filter") {
        query[format!("{}Filter", kind.to_lowercase())] = object;
    } else {
        query
            .as_object_mut()
            .unwrap()
            .extend(object.as_object().unwrap().clone());
    }
    json!({"kind": "InsightVizNode", "source": query})
}
