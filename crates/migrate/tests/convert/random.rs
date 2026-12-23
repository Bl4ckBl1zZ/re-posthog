//! Property tests: no panic, a second conversion changes nothing, unknown input always
//! gives a note, and what is `Ready` fits PostHog's schema.

use app_migrate::convert::{
    CohortRow, Conversion, FlagRow, NoteKind, OldForms, Outcome, convert_action, convert_cohort,
    convert_dashboard_filters, convert_flag, convert_insight, convert_tile_overrides,
};
use proptest::prelude::*;
use serde_json::{Map, Value, json};

use crate::schema::errors;

/// Words that mean something to the converters, so that random input gets past the
/// first check.
const WORDS: &[&str] = &[
    "insight",
    "TRENDS",
    "FUNNELS",
    "RETENTION",
    "PATHS",
    "STICKINESS",
    "LIFECYCLE",
    "SESSIONS",
    "events",
    "actions",
    "data_warehouse",
    "groups",
    "new_entity",
    "id",
    "type",
    "order",
    "math",
    "math_property",
    "sum",
    "dau",
    "total",
    "hogql",
    "unique_group",
    "properties",
    "AND",
    "OR",
    "values",
    "value",
    "key",
    "operator",
    "exact",
    "icontains",
    "is_set",
    "in",
    "not_in",
    "cohort",
    "person",
    "event",
    "group",
    "group_type_index",
    "negation",
    "element",
    "email__icontains",
    "date_from",
    "date_to",
    "all",
    "explicit_date",
    "interval",
    "minute",
    "day",
    "display",
    "ActionsLineGraph",
    "FunnelViz",
    "shown_as",
    "Stickiness",
    "Lifecycle",
    "breakdown",
    "breakdown_type",
    "breakdowns",
    "property",
    "undefined",
    "compare",
    "formula",
    "hidden_legend_keys",
    "1",
    "funnel_window_days",
    "funnel_viz_type",
    "steps",
    "exclusions",
    "funnel_from_step",
    "funnel_to_step",
    "bin_count",
    "auto",
    "period",
    "w",
    "target_entity",
    "returning_entity",
    "path_type",
    "$pageview",
    "include_event_types",
    "funnel_paths",
    "funnel_path_after_step",
    "funnel_filter",
    "funnel_step",
    "kind",
    "source",
    "InsightVizNode",
    "DataTableNode",
    "DataVisualizationNode",
    "TrendsQuery",
    "FunnelsQuery",
    "RetentionQuery",
    "PathsQuery",
    "StickinessQuery",
    "LifecycleQuery",
    "HogQLQuery",
    "PersonsNode",
    "EventsNode",
    "ActionsNode",
    "GroupNode",
    "nodes",
    "series",
    "query",
    "version",
    "trendsFilter",
    "stickinessFilter",
    "funnelsFilter",
    "retentionFilter",
    "pathsFilter",
    "showMean",
    "hiddenLegendIndexes",
    "resultCustomizations",
    "resultCustomizationBy",
    "position",
    "assignmentBy",
    "{\"series\":0,\"compare_label\":\"current\"}",
    "compareFilter",
    "dateRange",
    "breakdownFilter",
    "filterTestAccounts",
    "filter_test_accounts",
    "ignoreDashboardFilters",
    "action_id",
    "event_id",
    "days",
    "count",
    "count_operator",
    "gte",
    "behavioral",
    "event_type",
    "performed_event",
    "performed_event_multiple",
    "time_value",
    "time_interval",
    "operator_value",
    "event_filters",
    "bytecode",
    "rollout_percentage",
    "multivariate",
    "variants",
    "variant",
    "payloads",
    "super_groups",
    "holdout_groups",
    "holdout-3",
    "holdout",
    "exclusion_percentage",
    "$feature_enrollment/k",
    "aggregation_group_type_index",
    "flag",
    "min",
    "url",
    "url_matching",
    "regex",
    "text",
    "selector",
    "steps_json",
    "0",
    "true",
    "-1",
    "0.5",
    "",
    "{X}",
    "[1]",
    "{}",
];

fn word() -> impl Strategy<Value = String> {
    prop_oneof![8 => prop::sample::select(WORDS).prop_map(str::to_owned), 1 => ".{0,8}"]
}

fn json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        1 => Just(Value::Null),
        2 => any::<bool>().prop_map(Value::from),
        2 => (-3i64..120).prop_map(Value::from),
        1 => any::<i64>().prop_map(Value::from),
        1 => any::<u64>().prop_map(Value::from),
        1 => any::<f64>().prop_map(Value::from),
        8 => word().prop_map(Value::from),
    ];
    leaf.prop_recursive(6, 60, 6, |inner| {
        prop_oneof![
            2 => prop::collection::vec(inner.clone(), 0..5).prop_map(Value::from),
            4 => prop::collection::vec((word(), inner.clone()), 0..7)
                .prop_map(|pairs| pairs.into_iter().collect::<Map<_, _>>().into()),
            // JSON in a string
            1 => inner.prop_map(|v| v.to_string().into()),
        ]
    })
}

fn object() -> impl Strategy<Value = Value> {
    prop::collection::vec((word(), json_value()), 0..9)
        .prop_map(|pairs| pairs.into_iter().collect::<Map<_, _>>().into())
}

/// Filters that look like real ones: known keys, mostly fitting values.
fn legacy_filters() -> impl Strategy<Value = Value> {
    let insight = prop::sample::select(vec![
        "TRENDS",
        "FUNNELS",
        "RETENTION",
        "PATHS",
        "STICKINESS",
        "LIFECYCLE",
    ]);
    let leaf = (
        word(),
        json_value(),
        prop::sample::select(vec!["event", "person", "cohort", "group", "hogql"]),
    )
        .prop_map(|(key, value, kind)| json!({"key": key, "value": value, "type": kind}));
    let leaves = prop::collection::vec(leaf, 0..3).boxed();
    let entity = (word(), word(), leaves.clone()).prop_map(
        |(id, math, properties)| json!({"id": id, "math": math, "properties": properties}),
    );
    let entities = prop::collection::vec(entity, 0..3);
    (insight, entities, leaves, object()).prop_map(|(insight, events, properties, extra)| {
        let mut filters = extra;
        filters["insight"] = insight.into();
        filters["events"] = events.into();
        filters["properties"] = properties.into();
        filters
    })
}

type Again<'a> = &'a dyn Fn(&Value) -> Conversion;

/// The rules that hold for every converter. `again` converts a result a second time.
fn holds(first: &Conversion, again: Again) -> Result<(), TestCaseError> {
    if first.outcome != Outcome::Ready {
        prop_assert!(first.notes.iter().any(|n| n.kind == NoteKind::Unsupported));
    }
    if first.outcome == Outcome::Failed {
        return Ok(());
    }
    let second = again(&first.value);
    prop_assert_eq!(&second.value, &first.value);
    // Input that could not be read is not in the result, so a second run cannot know that
    // it was there: `KeptOnly` may become `Ready`. Every other change is a mistake.
    if first.outcome == Outcome::Ready {
        prop_assert_eq!(second.outcome, Outcome::Ready, "{:?}", second.notes);
    } else {
        prop_assert_ne!(second.outcome, Outcome::Failed, "{:?}", second.notes);
    }
    let news: Vec<_> = second
        .notes
        .iter()
        .filter(|n| n.kind != NoteKind::Unsupported)
        .collect();
    prop_assert!(news.is_empty(), "{:?}", news);
    Ok(())
}

/// Without empty lists and objects, empty text and null, which say nothing.
fn said(value: &Value) -> Value {
    let blank = |v: &Value| [json!(null), json!(""), json!([]), json!({})].contains(v);
    match value {
        Value::Array(items) => {
            let said: Vec<_> = items.iter().map(said).filter(|v| !blank(v)).collect();
            if said.is_empty() {
                Value::Null
            } else {
                said.into()
            }
        }
        Value::Object(map) => {
            let said: Map<_, _> = map
                .iter()
                .map(|(k, v)| (k.clone(), said(v)))
                .filter(|(_, v)| !blank(v))
                .collect();
            if said.is_empty() {
                Value::Null
            } else {
                said.into()
            }
        }
        other if blank(other) => Value::Null,
        other => other.clone(),
    }
}

/// A value that differs from the stored one must have a note that says so.
fn noted(stored: &Value, result: &Conversion) -> Result<(), TestCaseError> {
    prop_assert!(
        said(&result.value) == said(stored) || !result.notes.is_empty(),
        "{}",
        result.value
    );
    Ok(())
}

fn fits(result: &Conversion, definition: &str) -> Result<(), TestCaseError> {
    if result.outcome == Outcome::Ready
        && result.notes.iter().all(|n| n.kind != NoteKind::Unsupported)
    {
        let found = errors(&result.value, definition);
        prop_assert!(found.is_empty(), "{:?}\n{}", found, result.value);
    }
    Ok(())
}

fn insight_holds(result: &Conversion) -> Result<(), TestCaseError> {
    holds(result, &|v| convert_insight(Some(v), None))?;
    let kind = result.value["kind"].as_str().unwrap_or_default().to_owned();
    if [
        "InsightVizNode",
        "DataTableNode",
        "DataVisualizationNode",
        "HogQLQuery",
    ]
    .contains(&kind.as_str())
    {
        fits(result, &kind)?;
    }
    Ok(())
}

/// More with `CONVERT_CASES`, to look for rare failures.
fn cases() -> u32 {
    let cases = std::env::var("CONVERT_CASES").ok();
    cases.and_then(|c| c.parse().ok()).unwrap_or(3000)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(), failure_persistence: None, ..Default::default() })]

    #[test]
    fn insights(query in json_value(), filters in legacy_filters()) {
        insight_holds(&convert_insight(None, Some(&filters)))?;
        insight_holds(&convert_insight(Some(&query), None))?;
        insight_holds(&convert_insight(Some(&query), Some(&filters)))?;
    }

    #[test]
    fn queries(kind in 0usize..7, source in object(), wrapper in object()) {
        let mut source = source;
        source["kind"] = ["TrendsQuery", "FunnelsQuery", "RetentionQuery", "PathsQuery", "StickinessQuery", "LifecycleQuery", "HogQLQuery"][kind].into();
        let mut wrapper = wrapper;
        wrapper["kind"] = if kind == 6 { "DataVisualizationNode" } else { "InsightVizNode" }.into();
        wrapper["source"] = source.clone();
        for query in [source, wrapper] {
            let result = convert_insight(Some(&query), None);
            insight_holds(&result)?;
            noted(&query, &result)?;
        }
    }

    #[test]
    fn dashboards(filters in prop_oneof![json_value(), object()]) {
        let result = convert_dashboard_filters(&filters);
        holds(&result, &convert_dashboard_filters)?;
        fits(&result, "DashboardFilter")?;
        let result = convert_tile_overrides(&filters);
        holds(&result, &convert_tile_overrides)?;
        if !filters.is_null() {
            noted(&filters, &result)?;
        }
        fits(&result, "TileFilters")?;
    }

    #[test]
    fn cohorts(filters in prop_oneof![Just(Value::Null), json_value(), object()], groups in json_value(),
               query in prop_oneof![3 => Just(Value::Null), 1 => object()], is_static: bool) {
        let row = CohortRow { filters: Some(&filters), groups: Some(&groups), query: Some(&query), is_static };
        let result = convert_cohort(row);
        crate::flags::same_cohort_for_the_server(&filters, &result);
        holds(&result, &|v| convert_cohort(CohortRow {
            filters: Some(&v["filters"]), groups: None, query: Some(&v["query"]), is_static,
        }))?;
    }

    #[test]
    fn cohort_trees(leaves in prop::collection::vec(object(), 1..4), kinds in prop::collection::vec(0usize..4, 4), group in "AND|OR|and|property|XOR") {
        let mut leaves = leaves;
        for (leaf, kind) in leaves.iter_mut().zip(kinds) {
            leaf["type"] = ["person", "cohort", "behavioral", "static-cohort"][kind].into();
            leaf["key"] = "id".into();
        }
        let filters = json!({"properties": {"type": "OR", "values": [{"type": group, "values": leaves}]}});
        let result = convert_cohort(CohortRow { filters: Some(&filters), ..Default::default() });
        crate::flags::same_cohort_for_the_server(&filters, &result);
        holds(&result, &|v| convert_cohort(CohortRow { filters: Some(&v["filters"]), ..Default::default() }))?;
    }

    #[test]
    fn cohort_groups(groups in prop::collection::vec(object(), 1..4), used in 0usize..3) {
        let mut groups = groups;
        let key = ["event_id", "action_id", "days"][used];
        groups[0][key] = 3.into();
        let groups = groups.into();
        let result = convert_cohort(CohortRow { groups: Some(&groups), ..Default::default() });
        holds(&result, &|v| convert_cohort(CohortRow { filters: Some(&v["filters"]), ..Default::default() }))?;
    }

    #[test]
    fn actions(steps in prop::collection::vec(prop_oneof![1 => json_value(), 4 => object()], 0..4), old: bool) {
        let result = if old {
            convert_action(None, &steps)
        } else {
            let steps = steps.into();
            let result = convert_action(Some(&steps), &[]);
            noted(&steps, &result)?;
            result
        };
        holds(&result, &|v| convert_action(Some(v), &[]))?;
    }

    #[test]
    fn flags(filters in prop_oneof![1 => json_value(), 4 => object()],
             group in object(), with_group: bool, column in prop::option::of(any::<f64>()), encrypted: bool) {
        let mut filters = filters;
        if with_group && filters.is_object() {
            filters["groups"] = json!([group]);
        }
        let convert = |filters: &Value, rollout_percentage| {
            convert_flag(FlagRow { filters, rollout_percentage, has_encrypted_payloads: encrypted, old: OldForms::default() })
        };
        let result = convert(&filters, column);
        crate::flags::same_for_the_server(&filters, &result);
        noted(&filters, &result)?;
        holds(&result, &|v| convert(v, None))?;
    }

    #[test]
    fn unknown_input_gives_a_note(key in "[a-z]{5}_[a-z]{12}", value in 1i64..9) {
        let with = |mut object: Value| { object[&key] = value.into(); object };
        let step = json!([with(json!({"event": "a"}))]);
        let cohort = json!({"properties": {"type": "AND", "values": [with(json!({"type": "person", "key": "a", "value": 1, "operator": "exact"}))]}});
        let flag = json!({"groups": [with(json!({"properties": []}))]});
        for kind in ["TRENDS", "FUNNELS", "RETENTION", "PATHS", "STICKINESS", "LIFECYCLE"] {
            let result = convert_insight(None, Some(&with(json!({"insight": kind}))));
            prop_assert!(result.notes.iter().any(|n| n.path.starts_with("[key") && n.kind == NoteKind::Lossy));
        }
        for result in [
            convert_insight(None, Some(&json!({"events": [with(json!({"id": "a"}))]}))),
            convert_insight(None, Some(&json!({"events": [{"id": "a", "properties": [with(json!({"key": "a", "value": 1, "type": "event"}))]}]}))),
            convert_insight(Some(&with(json!({"kind": "TrendsQuery", "series": []}))), None),
            convert_dashboard_filters(&with(json!({}))),
            convert_tile_overrides(&with(json!({}))),
            convert_action(Some(&step), &[]),
            convert_cohort(CohortRow { filters: Some(&cohort), ..Default::default() }),
            convert_cohort(CohortRow { groups: Some(&json!([with(json!({"event_id": "a"}))])), ..Default::default() }),
            convert_flag(FlagRow { filters: &flag, rollout_percentage: None, has_encrypted_payloads: false, old: OldForms::default() }),
        ] {
            prop_assert!(result.notes.iter().any(|n| n.path.contains("[key")), "{:?}", result);
        }
    }
}

#[test]
fn deep_input_does_not_overflow() {
    // Deeper than JSON text can be read. Without `json!`, which recurses itself.
    let mut deep = json!([]);
    for _ in 0..5_000 {
        deep = Value::Array(vec![deep]);
    }
    for result in [
        convert_insight(Some(&deep), None),
        convert_dashboard_filters(&deep),
        convert_action(Some(&deep), &[]),
        convert_cohort(CohortRow {
            filters: Some(&deep),
            ..Default::default()
        }),
        convert_flag(FlagRow {
            filters: &deep,
            rollout_percentage: None,
            has_encrypted_payloads: false,
            old: OldForms::default(),
        }),
    ] {
        assert_eq!(
            (result.outcome, result.value),
            (Outcome::Failed, Value::Null)
        );
    }
}

#[test]
fn deepest_storable_input() {
    // In each place that recurses; `serde_json` reads 128 levels.
    let mut group = json!({"type": "AND", "values": []});
    for _ in 0..60 {
        group = json!({"type": "OR", "values": [group, {"key": "a", "value": 1}]});
    }
    let filters = json!({"properties": group, "events": [{"id": "a", "properties": group}]});
    insight_holds(&convert_insight(None, Some(&filters))).unwrap();
}

/// Puts a value that is easy to find at every known key. It must be in the result, or a
/// note must name the key.
#[test]
fn nothing_disappears_silently() {
    let kinds = [
        "TRENDS",
        "FUNNELS",
        "RETENTION",
        "PATHS",
        "STICKINESS",
        "LIFECYCLE",
    ];
    let marks = [
        json!("sentinel"),
        json!(7771),
        json!(["sentinel"]),
        json!({"sentinel": "sentinel"}),
        json!(-7771),
        json!("7771"),
    ];
    let mut silent = Vec::new();
    let mut check = |name: String, key: &str, mark: &Value, result: Conversion| {
        let text = result.value.to_string();
        let found = text.contains("sentinel") || text.contains("7771");
        if !found && !result.notes.iter().any(|n| n.path.contains(key)) {
            silent.push(format!("{name} {key} = {mark}"));
        }
    };
    let keys = |text: &str| {
        text.split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let insight = keys(
        "actions events data_warehouse groups properties date_from date_to explicit_date interval shown_as session \
         filter_test_accounts sampling_factor aggregation_group_type_index breakdown breakdown_type breakdowns \
         breakdown_limit breakdown_normalize_url breakdown_group_type_index breakdown_hide_other_aggregation \
         breakdown_histogram_bin_count compare compare_to smoothing_intervals show_legend hidden_legend_keys \
         aggregation_axis_format aggregation_axis_prefix aggregation_axis_postfix decimal_places formula display \
         show_values_on_series show_percent_stack_view show_labels_on_series show_label_on_series y_axis_scale_type \
         funnel_viz_type funnel_order_type funnel_from_step funnel_to_step funnel_window_interval \
         funnel_window_interval_unit funnel_window_days funnel_step_reference breakdown_attribution_type \
         breakdown_attribution_value bin_count layout funnel_aggregate_by_hogql exclusions retention_type \
         retention_reference total_intervals period target_entity returning_entity show_mean \
         mean_retention_calculation cumulative paths_hogql_expression include_event_types include_custom_events \
         path_type start_point end_point path_groupings exclude_events step_limit path_replacements \
         local_path_cleaning_filters edge_limit min_edge_weight max_edge_weight funnel_paths funnel_filter \
         toggledLifecycles computed_as new_entity",
    );
    for kind in kinds {
        for key in &insight {
            for mark in &marks {
                // Some keys are only read next to others.
                for extra in [
                    json!({}),
                    json!({"funnel_window_days": 3, "breakdowns": [{"property": "a"}, {"property": "b"}], "include_event_types": ["$screen"]}),
                ] {
                    let mut filters = extra;
                    filters["insight"] = kind.into();
                    filters[key] = mark.clone();
                    check(
                        kind.into(),
                        key,
                        mark,
                        convert_insight(None, Some(&filters)),
                    );
                }
            }
        }
        let entity = keys(
            "id name custom_name order math math_property math_property_type math_hogql math_group_type_index properties negation",
        );
        for key in &entity {
            for mark in &marks {
                let mut entity = json!({"id": "a"});
                entity[key] = mark.clone();
                // The order is in the result as the order of the list.
                if key != "order" {
                    // These two have no series, and the note names the whole list.
                    let key = if ["RETENTION", "PATHS"].contains(&kind) {
                        "events"
                    } else {
                        key
                    };
                    check(
                        format!("{kind} event"),
                        key,
                        mark,
                        convert_insight(None, Some(&json!({"insight": kind, "events": [entity]}))),
                    );
                }
            }
        }
        for key in [
            "property",
            "type",
            "normalize_url",
            "histogram_bin_count",
            "group_type_index",
        ] {
            for mark in &marks {
                for place in 0..2 {
                    let mut items = json!([{"property": "a"}, {"property": "b"}]);
                    items[place][key] = mark.clone();
                    let filters = json!({"insight": kind, "breakdowns": items});
                    check(
                        format!("{kind} breakdown {place}"),
                        if ["TRENDS", "FUNNELS"].contains(&kind) {
                            key
                        } else {
                            "breakdowns"
                        },
                        mark,
                        convert_insight(None, Some(&filters)),
                    );
                }
            }
        }
    }
    for key in keys(
        "properties date_from date_to interval filterTestAccounts breakdown_filter compareFilter explicitDate",
    ) {
        for mark in &marks {
            check(
                "dashboard".into(),
                &key,
                mark,
                convert_dashboard_filters(&json!({&key: mark})),
            );
            check(
                "tile".into(),
                &key,
                mark,
                convert_tile_overrides(&json!({&key: mark})),
            );
        }
    }
    for key in keys(
        "event properties selector tag_name text text_matching href href_matching url url_matching name",
    ) {
        for mark in &marks {
            check(
                "action".into(),
                &key,
                mark,
                convert_action(Some(&json!([{&key: mark}])), &[]),
            );
        }
    }
    for key in
        keys("action_id event_id days count count_operator label start_date end_date properties")
    {
        for mark in &marks {
            let mut group = json!({"event_id": "a"});
            group[&key] = mark.clone();
            check(
                "cohort group".into(),
                &key,
                mark,
                convert_cohort(CohortRow {
                    groups: Some(&json!([group])),
                    ..Default::default()
                }),
            );
        }
    }
    for key in keys(
        "key value operator negation event_type time_value time_interval operator_value event_filters explicit_datetime \
                     seq_event seq_event_type seq_time_value seq_time_interval min_periods total_periods",
    ) {
        for mark in &marks {
            let mut leaf = json!({"type": "behavioral", "key": "a", "value": "performed_event", "event_type": "events", "time_value": 1, "time_interval": "day"});
            leaf[&key] = mark.clone();
            let filters = json!({"properties": {"type": "OR", "values": [leaf]}});
            check(
                "cohort leaf".into(),
                &key,
                mark,
                convert_cohort(CohortRow {
                    filters: Some(&filters),
                    ..Default::default()
                }),
            );
        }
    }
    for key in ["filterTestAccounts", "other"] {
        for mark in &marks {
            let mut filters = json!({"properties": {"type": "AND", "values": [{"type": "cohort", "key": "id", "value": 1}]}});
            filters[key] = mark.clone();
            let row = CohortRow {
                filters: Some(&filters),
                ..Default::default()
            };
            check("cohort".into(), key, mark, convert_cohort(row));
        }
    }
    for key in keys(
        "properties rollout_percentage multivariate payloads super_groups holdout_groups holdout feature_enrollment \
                     aggregation_group_type_index version",
    ) {
        for mark in &marks {
            for with_groups in [false, true] {
                let mut filters = json!({&key: mark});
                if with_groups {
                    filters["groups"] = json!([]);
                }
                let row = FlagRow {
                    filters: &filters,
                    rollout_percentage: None,
                    has_encrypted_payloads: false,
                    old: OldForms::default(),
                };
                check(
                    format!("flag, groups {with_groups}"),
                    &key,
                    mark,
                    convert_flag(row),
                );
            }
        }
    }
    assert!(
        silent.is_empty(),
        "{} silent:\n{}",
        silent.len(),
        silent.join("\n")
    );
}
