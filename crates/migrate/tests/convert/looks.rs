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

#[test]
fn a_lost_look_is_named() {
    let filter =
        json!({"annotationsStyle": "lines", "showLegend": true, "legendPosition": "right"});
    let mut query = trends(filter);
    query["source"]["dataColorTheme"] = json!(3);
    let result = convert_insight(Some(&query), None);
    let look = result.looks.first().unwrap();
    assert_eq!(
        (look.what, look.key.as_str()),
        ("colour theme of the insight", "TrendsQuery.dataColorTheme")
    );
    let expected = [
        "TrendsQuery.dataColorTheme",
        "TrendsFilter.annotationsStyle",
        "TrendsFilter.legendPosition",
    ];
    assert_eq!(keys(&query), expected);
    // Kept, so that it works as soon as somebody builds it.
    assert_eq!(
        result.value["source"]["trendsFilter"]["annotationsStyle"],
        "lines"
    );
}

#[test]
fn what_looks_the_same_is_not_lost() {
    // What PostHog does without the key, and the place of a legend that is not shown.
    let filter = json!({"annotationsStyle": "markers", "showAnnotations": true, "chartStyle": {},
        "showLabelsOnSeries": false, "metricLineIncreaseColor": null, "legendPosition": "right"});
    assert_eq!(keys(&trends(filter)), Vec::<String>::new());
    let chart = json!({"xAxis": {"column": "day", "settings": {"formatting": {"prefix": "", "suffix": ""}}},
        "yAxis": [{"column": "n", "settings": {"formatting": {"style": "none"},
            "display": {"yAxisPosition": "left", "trendLine": false}}}],
        "leftYAxisSettings": {"scale": "linear", "startAtZero": true}, "goalLines": []});
    let query = sql(
        "ActionsLineGraph",
        chart,
        json!({"conditionalFormatting": []}),
    );
    assert_eq!(keys(&query), Vec::<String>::new());
}

#[test]
fn looks_deep_in_a_sql_insight_are_named() {
    let chart = json!({"yAxis": [{"column": "n", "settings": {"formatting": {"suffix": " €"},
            "display": {"label": "Orders"}}}],
        "rightYAxisSettings": {"scale": "logarithmic"}, "heatmap": {"nullLabel": "-"}});
    let rule = json!({"id": "a", "templateId": "number", "columnName": "n", "bytecode": [], "input": "1", "color": "#fff"});
    let query = sql(
        "TwoDimensionalHeatmap",
        chart,
        json!({"conditionalFormatting": [rule]}),
    );
    let mut found = keys(&query);
    found.sort();
    let expected = [
        "ChartSettingsDisplay.label",
        "ChartSettingsFormatting.suffix",
        "DataVisualizationNode.display",
        "HeatmapSettings.nullLabel",
        "TableSettings.conditionalFormatting",
        "YAxisSettings.scale",
    ];
    assert_eq!(found, expected);
}

#[test]
fn also_in_the_old_filter_format() {
    let old = json!({"insight": "TRENDS", "events": [{"id": "order", "type": "events", "order": 0}],
        "show_labels_on_series": true});
    let result = convert_insight(None, Some(&old));
    let keys: Vec<_> = result.looks.iter().map(|look| look.key.as_str()).collect();
    assert_eq!(keys, ["TrendsFilter.showLabelsOnSeries"]);
}

/// Each of the list, one by one, is found in an insight that has it.
#[test]
fn every_look_of_the_list_is_found() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../web/src/features/insights/lost-looks.json"
    );
    let list: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut count = 0;
    for (owner, looks) in list.as_object().unwrap() {
        for (key, look) in looks.as_object().unwrap() {
            let schema = &SCHEMA["definitions"][owner]["properties"][key];
            let mut object = json!({key: example(schema, look["same"].as_array())});
            if let Some(other) = look["only_with"].as_str() {
                object[other] = json!(true);
            }
            let found = convert_insight(Some(&around(owner, object)), None).looks;
            let name = format!("{owner}.{key}");
            assert!(found.iter().any(|look| look.key == name), "{name}");
            count += 1;
        }
    }
    assert!(count > 80, "{count}");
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
        "YAxisSettings" => return chart("leftYAxisSettings"),
        "HeatmapSettings" => return chart("heatmap"),
        "ChartSettingsDisplay" | "ChartSettingsFormatting" => {
            let key = owner.trim_start_matches("ChartSettings").to_lowercase();
            let axis = json!([{"column": "n", "settings": {key: object}}]);
            return sql("ActionsLineGraph", json!({"yAxis": axis}), json!({}));
        }
        "DataVisualizationNode" => {
            return sql(object["display"].as_str().unwrap(), json!({}), json!({}));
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
