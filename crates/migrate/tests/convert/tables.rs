//! One table for each kind of object and each generation of its format.

use app_migrate::convert::{
    CohortRow, Conversion, NoteKind, Outcome, convert_action, convert_cohort,
    convert_dashboard_filters, convert_insight, convert_tile_overrides,
};
use serde_json::{Value, json};

use crate::paths;
use crate::schema::errors;

use NoteKind::{Changed, Lossy, Unsupported};
use Outcome::{Failed, KeptOnly, Ready};

fn filters(filters: Value) -> Conversion {
    convert_insight(None, Some(&filters))
}

/// Converts `extra` as part of an insight and compares one place in the result.
#[track_caller]
fn gives(insight: &str, extra: Value, place: &str, expected: Value) -> Conversion {
    let mut input = json!({"insight": insight, "events": [{"id": "a"}]});
    input
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let result = filters(input);
    let found = result.value["source"]
        .pointer(place)
        .cloned()
        .unwrap_or_default();
    assert_eq!(found, expected, "{result:#?}");
    if result.outcome == Ready {
        assert_eq!(
            errors(&result.value, "InsightVizNode"),
            Vec::<String>::new()
        );
    }
    result
}

fn leaf(key: &str, operator: &str, value: Value) -> Value {
    json!({"key": key, "operator": operator, "value": value, "type": "event"})
}

fn group(values: Value) -> Value {
    json!({"type": "AND", "values": [{"type": "AND", "values": values}]})
}

#[test]
fn which_column_counts() {
    let trends = json!({"kind": "TrendsQuery", "series": [], "version": 4});
    let viz = json!({"kind": "InsightVizNode", "source": trends});
    let old = json!({"insight": "PATHS"});
    // `query` wins, and a finished one stays as it is without a note.
    let both = convert_insight(Some(&viz), Some(&old));
    assert_eq!(
        (both.value, both.outcome, both.notes.len()),
        (viz.clone(), Ready, 0)
    );
    // A bare query gets the node around it.
    assert_eq!(convert_insight(Some(&trends), None).value, viz);
    // An empty or kindless `query` does not count.
    for query in [json!(null), json!({}), json!({"x": 1})] {
        let result = convert_insight(Some(&query), Some(&old));
        assert_eq!(result.value["source"]["kind"], "PathsQuery");
    }
    for (query, filters) in [
        (None, None),
        (Some(json!({})), Some(json!({}))),
        (None, Some(json!([1]))),
        (Some(json!({"x": 1})), None),
        (None, Some(json!({"insight": "NOPE"}))),
    ] {
        let result = convert_insight(query.as_ref(), filters.as_ref());
        assert_eq!(result.outcome, Failed);
        assert_ne!(paths(&result, Unsupported), Vec::<&str>::new());
    }
}

#[test]
fn kind_of_insight() {
    for (input, kind, outcome) in [
        (json!({"events": [{"id": "a"}]}), "TrendsQuery", Ready),
        (json!({"insight": "trends"}), "TrendsQuery", Ready),
        (json!({"insight": "FUNNELS"}), "FunnelsQuery", Ready),
        (json!({"insight": "RETENTION"}), "RetentionQuery", Ready),
        (json!({"insight": "PATHS"}), "PathsQuery", Ready),
        (json!({"insight": "STICKINESS"}), "StickinessQuery", Ready),
        (json!({"insight": "LIFECYCLE"}), "LifecycleQuery", Ready),
        (
            json!({"insight": "TRENDS", "shown_as": "Stickiness"}),
            "StickinessQuery",
            Ready,
        ),
        (
            json!({"insight": "TRENDS", "shown_as": "Lifecycle"}),
            "LifecycleQuery",
            Ready,
        ),
        (
            json!({"insight": "FUNNELS", "shown_as": "Stickiness"}),
            "StickinessQuery",
            Ready,
        ),
        (
            json!({"insight": "SESSIONS", "session": "avg"}),
            "TrendsQuery",
            Ready,
        ),
    ] {
        let result = filters(input.clone());
        assert_eq!(result.value["source"]["kind"], kind, "{input}");
        assert_eq!(result.outcome, outcome, "{input}");
        assert_eq!(
            errors(&result.value, "InsightVizNode"),
            Vec::<String>::new()
        );
    }
    assert_eq!(
        paths(&filters(json!({"insight": "SESSIONS"})), Lossy),
        ["insight"]
    );
}

#[test]
fn properties_in_every_generation() {
    let email = leaf("email", "icontains", json!("x"));
    for (stored, expected) in [
        // as a map
        (json!({"email__icontains": "x"}), group(json!([email]))),
        (
            json!({"email": "x"}),
            group(json!([leaf("email", "exact", json!("x"))])),
        ),
        (
            json!({"a__is_not": 1, "b": 2}),
            group(json!([
                leaf("a", "is_not", json!(1)),
                leaf("b", "exact", json!(2))
            ])),
        ),
        (
            json!({"my__key": "x"}),
            group(json!([leaf("my__key", "exact", json!("x"))])),
        ),
        (
            json!({"my__key__gt": 1}),
            group(json!([leaf("my__key", "gt", json!(1))])),
        ),
        // as a list, also as text
        (json!([email]), group(json!([email]))),
        (json!(json!([email]).to_string()), group(json!([email]))),
        (
            json!([{"key": "a", "value": "x"}]),
            group(json!([leaf("a", "exact", json!("x"))])),
        ),
        (
            json!([{"key": "a", "values": ["x", null], "type": "events"}]),
            group(json!([leaf("a", "exact", json!(["x"]))])),
        ),
        // a filter without a list
        (email.clone(), group(json!([email]))),
        // as groups
        (
            json!({"type": "OR", "values": [email]}),
            json!({"type": "AND", "values": [{"type": "OR", "values": [email]}]}),
        ),
        (
            json!({"type": "or", "values": [{"type": "and", "values": [email, {}]}]}),
            json!({"type": "OR", "values": [{"type": "AND", "values": [email]}]}),
        ),
        (
            json!({"type": "OR", "values": [email, {"type": "AND", "values": [email]}]}),
            json!({"type": "OR", "values": [{"type": "AND", "values": [email]}, {"type": "AND", "values": [email]}]}),
        ),
        (json!([]), json!(null)),
        (json!({}), json!(null)),
    ] {
        let result = gives(
            "TRENDS",
            json!({"properties": stored}),
            "/properties",
            expected,
        );
        assert_eq!(result.outcome, Ready, "{stored}");
    }
}

#[test]
fn old_filters_of_every_type() {
    let cohort =
        |operator: &str| json!({"key": "id", "type": "cohort", "value": 5, "operator": operator});
    for (stored, expected) in [
        (
            json!({"key": "id", "type": "cohort", "value": "5"}),
            cohort("in"),
        ),
        (
            json!({"key": "cohort", "type": "precalculated-cohort", "value": 5}),
            cohort("in"),
        ),
        (
            json!({"key": "id", "type": "static-cohort", "value": [5], "negation": true}),
            cohort("not_in"),
        ),
        // PostHog's converter lost this negation.
        (
            json!({"key": "id", "type": "cohort", "value": 5, "operator": "in", "negation": true}),
            cohort("not_in"),
        ),
        (
            json!({"key": "id", "type": "cohort", "value": 5, "operator": "exact"}),
            cohort("in"),
        ),
        (
            json!({"key": "1 = 1", "type": "hogql", "operator": "exact"}),
            json!({"key": "1 = 1", "type": "hogql"}),
        ),
        (
            json!({"key": "name", "type": "group", "value": "x", "group_type_index": "1"}),
            json!({"key": "name", "type": "group", "value": "x", "group_type_index": 1, "operator": "exact"}),
        ),
        (
            json!({"key": "a", "value": "x", "type": "event", "negation": false}),
            leaf("a", "exact", json!("x")),
        ),
    ] {
        let input = json!({"events": [{"id": "a", "properties": [stored]}]});
        let result = gives("TRENDS", input, "/series/0/properties/0", expected);
        assert_eq!(result.outcome, Ready);
    }
    // Leaving these out would change the numbers, so they block.
    for stored in [
        json!({"key": "id", "type": "cohort", "value": "all"}),
        json!({"key": "a", "type": "event", "value": 1, "operator": "sounds_like"}),
        json!({"key": "a", "type": "recording", "value": 1, "operator": "gt"}),
        json!({"key": "a", "type": "group", "value": 1}),
        json!({"key": "a", "type": "event", "value": {"x": 1}}),
        json!({"key": "a", "type": "event", "value": 1, "negation": true}),
        json!("text"),
        json!({"type": "OR", "values": [leaf("a", "gt", json!(1)), leaf("b", "gt", json!(1))]}),
    ] {
        let result = filters(json!({"events": [{"id": "a", "properties": [stored]}]}));
        assert_eq!(result.outcome, KeptOnly, "{stored}");
        assert_ne!(paths(&result, Unsupported), Vec::<&str>::new());
    }
}

#[test]
fn series() {
    let input = json!({
        "events": "[{\"id\": \"b\", \"order\": \"2\", \"custom_name\": \" Bee \"}, {\"id\": null, \"order\": 3}]",
        "actions": [{"id": "7", "order": 1, "name": "Act"}, {"id": null}],
        "new_entity": [{"id": "x"}],
    });
    let result = filters(input);
    assert_eq!(
        result.value["source"]["series"],
        json!([
            {"kind": "ActionsNode", "id": 7, "name": "Act"},
            {"kind": "EventsNode", "event": "b", "name": "b", "custom_name": "Bee"},
            {"kind": "EventsNode", "event": null, "name": "All events"},
        ])
    );
    assert_eq!(paths(&result, Lossy), ["actions[1].id"]);
    assert!(paths(&result, Changed).contains(&"new_entity"));

    let grouped = json!({"events": [], "groups": [{"type": "groups", "operator": "OR", "nestedFilters": [
        {"id": "a", "type": "events"}, {"id": 3, "type": "actions"},
    ]}]});
    let result = gives("FUNNELS", grouped, "/series/0/nodes/1/id", json!(3));
    assert_eq!(result.outcome, Ready);

    for (bad, path) in [
        (
            json!({"events": [{"id": "a", "math": "nope"}]}),
            "source.series[0].math",
        ),
        (json!({"actions": [{"id": "x"}]}), "source.series[0].id"),
        (json!({"events": "what"}), "events"),
        (json!({"events": [3]}), "events[0]"),
        (
            json!({"data_warehouse": [{"id": "t", "table_name": "t", "id_field": "id", "distinct_id_field": "d", "timestamp_field": "ts"}]}),
            "source.series[0]",
        ),
    ] {
        let result = filters(bad);
        assert_eq!(result.outcome, KeptOnly);
        assert!(
            paths(&result, Unsupported).contains(&path),
            "{path}: {result:#?}"
        );
    }
}

#[test]
fn math_per_kind() {
    let event = |math: &str| json!({"events": [{"id": "a", "math": math}]});
    gives(
        "TRENDS",
        event("weekly_active"),
        "/series/0/math",
        json!("weekly_active"),
    );
    gives(
        "FUNNELS",
        event("first_time_for_user"),
        "/series/0/math",
        json!("first_time_for_user"),
    );
    let dropped = gives("FUNNELS", event("dau"), "/series/0/math", json!(null));
    assert_eq!(
        paths(&dropped, Changed),
        ["events[0].math", "source.version"]
    );
    gives(
        "STICKINESS",
        event("monthly_active"),
        "/series/0/math",
        json!("monthly_active"),
    );
    let replaced = gives("STICKINESS", event("p90"), "/series/0/math", json!("dau"));
    assert!(paths(&replaced, Changed).contains(&"events[0].math"));
    gives("LIFECYCLE", event("total"), "/series/0/math", json!(null));
}

#[test]
fn dates_and_general_fields() {
    let dates = json!({"date_from": "all", "date_to": "2021-01-02", "explicit_date": "true"});
    let expected = json!({"date_from": "all", "date_to": "2021-01-02", "explicitDate": true});
    gives("TRENDS", dates, "/dateRange", expected);
    gives(
        "TRENDS",
        json!({"date_from": null}),
        "/dateRange",
        json!(null),
    );
    gives(
        "TRENDS",
        json!({"interval": "minute"}),
        "/interval",
        json!("hour"),
    );
    gives(
        "TRENDS",
        json!({"interval": "Week"}),
        "/interval",
        json!("week"),
    );
    let bad = gives(
        "TRENDS",
        json!({"interval": "eon"}),
        "/interval",
        json!(null),
    );
    assert_eq!(
        (bad.outcome, paths(&bad, Unsupported)),
        (KeptOnly, vec!["interval"])
    );
    gives(
        "TRENDS",
        json!({"filter_test_accounts": "true"}),
        "/filterTestAccounts",
        json!(true),
    );
    gives(
        "TRENDS",
        json!({"sampling_factor": "0.1"}),
        "/samplingFactor",
        json!(0.1),
    );
    gives(
        "TRENDS",
        json!({"sampling_factor": ""}),
        "/samplingFactor",
        json!(null),
    );
    gives(
        "FUNNELS",
        json!({"aggregation_group_type_index": "2"}),
        "/aggregation_group_type_index",
        json!(2),
    );
    let unknown = filters(json!({"insight": "TRENDS", "surprise": 1, "nothing": null}));
    assert_eq!(paths(&unknown, Lossy), ["[key 2]"]);
}

#[test]
fn old_breakdowns() {
    for (insight, stored, expected) in [
        (
            "TRENDS",
            json!({"breakdown": "$os"}),
            json!({"breakdown": "$os", "breakdown_type": "event"}),
        ),
        (
            "TRENDS",
            json!({"breakdown": "$os", "breakdown_type": "events"}),
            json!({"breakdown": "$os", "breakdown_type": "event"}),
        ),
        (
            "TRENDS",
            json!({"breakdown": false, "breakdown_type": "undefined"}),
            json!(null),
        ),
        (
            "TRENDS",
            json!({"breakdown": "[\"1\", \"all\"]", "breakdown_type": "cohort"}),
            json!({"breakdown": [1, "all"], "breakdown_type": "cohort"}),
        ),
        (
            "TRENDS",
            json!({"breakdowns": [{"value": "$os"}, {"property": "p", "type": "person"}], "breakdown_type": "event"}),
            json!({"breakdown_type": "event", "breakdowns": [{"property": "$os", "type": "event"}, {"property": "p", "type": "person"}]}),
        ),
        (
            "FUNNELS",
            json!({"breakdowns": [{"property": "p", "type": "person"}]}),
            json!({"breakdown": "p", "breakdown_type": "person"}),
        ),
        (
            "TRENDS",
            json!({"breakdown": "g", "breakdown_type": "group", "breakdown_group_type_index": 1, "breakdown_limit": "7", "breakdown_normalize_url": "false"}),
            json!({"breakdown": "g", "breakdown_type": "group", "breakdown_group_type_index": 1, "breakdown_limit": 7, "breakdown_normalize_url": false}),
        ),
    ] {
        let result = gives(insight, stored, "/breakdownFilter", expected);
        assert_eq!(result.outcome, Ready);
    }
    let four: Vec<_> = ["a", "b", "c", "d"].map(|p| json!({"property": p})).into();
    let result = gives(
        "TRENDS",
        json!({"breakdowns": four}),
        "/breakdownFilter/breakdowns/3",
        json!(null),
    );
    assert_eq!(paths(&result, Lossy), ["breakdowns"]);
    let mixed = json!({"insight": "FUNNELS", "breakdowns": [{"property": "a"}, {"property": "b"}]});
    let mixed = filters(mixed);
    // Our funnels can do it, and PostHog's show nothing.
    assert_eq!(mixed.outcome, Ready);
    assert_eq!(
        mixed.value["source"]["breakdownFilter"]["breakdowns"][1]["property"],
        "b"
    );
    let retention = json!({"insight": "RETENTION", "breakdown": "a"});
    assert_eq!(paths(&filters(retention), Lossy), ["breakdown"]);
}

#[test]
fn trends_fields() {
    let result = gives(
        "TRENDS",
        json!({"formula": "A/B", "compare": "true", "display": "ActionsPie", "show_labels_on_series": true,
               "hidden_legend_keys": {"1": true, "2": false}, "smoothing_intervals": "3"}),
        "/trendsFilter",
        json!({"formula": "A/B", "display": "ActionsPie", "showLabelsOnSeries": true, "smoothingIntervals": 3,
               "resultCustomizationBy": "position",
               // Position 1 is the previous period of the only series, and shares its style.
               "resultCustomizations": {"0": {"assignmentBy": "position", "hidden": true}}}),
    );
    assert_eq!(
        result.value["source"]["compareFilter"],
        json!({"compare": true})
    );
    assert_eq!(result.value["source"]["version"], 4);
    let odd = gives(
        "TRENDS",
        json!({"display": "Nope"}),
        "/trendsFilter",
        json!(null),
    );
    assert_eq!(paths(&odd, Lossy), ["display"]);
}

#[test]
fn funnel_fields() {
    let window =
        |n: i64, unit: &str| json!({"funnelWindowInterval": n, "funnelWindowIntervalUnit": unit});
    gives(
        "FUNNELS",
        json!({"funnel_window_days": "14"}),
        "/funnelsFilter",
        window(14, "day"),
    );
    let newer = json!({"funnel_window_days": 14, "funnel_window_interval": 2, "funnel_window_interval_unit": "WEEK"});
    gives("FUNNELS", newer, "/funnelsFilter", window(2, "week"));
    gives(
        "FUNNELS",
        json!({"funnel_window_days": 0}),
        "/funnelsFilter",
        json!(null),
    );
    gives(
        "FUNNELS",
        json!({"display": "ActionsLineGraph"}),
        "/funnelsFilter",
        json!({"funnelVizType": "trends"}),
    );
    gives(
        "FUNNELS",
        json!({"display": "FunnelViz", "bin_count": "auto"}),
        "/funnelsFilter",
        json!(null),
    );
    gives(
        "FUNNELS",
        json!({"exclusions": [{"id": "x", "type": "events", "funnel_from_step": "0", "funnel_to_step": 1}]}),
        "/funnelsFilter/exclusions",
        json!([{"kind": "EventsNode", "event": "x", "name": "x", "funnelFromStep": 0, "funnelToStep": 1}]),
    );
    let bad = filters(json!({"insight": "FUNNELS", "exclusions": [{"id": "x"}]}));
    assert_eq!(bad.outcome, KeptOnly);
    gives(
        "FUNNELS",
        json!({"hidden_legend_keys": {"events/$pageview/0/Baseline": true, "Opera": true, "1": true}}),
        "/funnelsFilter/hiddenLegendBreakdowns",
        json!(["Opera", "Baseline"]),
    );
}

#[test]
fn retention_fields() {
    let result = gives(
        "RETENTION",
        json!({"period": "w", "total_intervals": "8", "show_mean": "false", "retention_type": "retention_recurring",
               "target_entity": "{\"id\": \"a\", \"type\": \"events\"}",
               "returning_entity": {"id": "4", "type": "actions", "properties": [{"key": "x", "value": 1}]}}),
        "/retentionFilter",
        json!({"period": "Week", "totalIntervals": 8, "meanRetentionCalculation": "simple", "retentionType": "retention_recurring",
               "targetEntity": {"id": "a", "type": "events"}, "returningEntity": {"id": 4, "type": "actions"}}),
    );
    assert_eq!(result.outcome, Ready);
    assert!(paths(&result, Changed).contains(&"returning_entity.properties"));
    gives(
        "RETENTION",
        json!({"period": "month"}),
        "/retentionFilter/period",
        json!("Month"),
    );
    let variable = gives(
        "RETENTION",
        json!({"target_entity": "{SIGNED_UP}"}),
        "/retentionFilter/targetEntity",
        json!(null),
    );
    assert_eq!(paths(&variable, Lossy), ["target_entity"]);
}

#[test]
fn paths_fields() {
    gives(
        "PATHS",
        json!({"path_type": "$screen"}),
        "/pathsFilter",
        json!({"includeEventTypes": ["$screen"]}),
    );
    gives("PATHS", json!({}), "/pathsFilter", json!({}));
    gives(
        "PATHS",
        json!({"path_groupings": "[\"/a/*\"]", "path_replacements": "true"}),
        "/pathsFilter",
        json!({"pathGroupings": ["/a/*"], "pathReplacements": true}),
    );
    let result = gives(
        "PATHS",
        json!({"funnel_paths": "funnel_path_after_step",
               "funnel_filter": {"events": [{"id": "a"}], "funnel_step": -1, "funnel_window_days": 3}}),
        "/funnelPathsFilter",
        json!({"funnelPathType": "funnel_path_after_step", "funnelStep": -1, "funnelSource": {
            "kind": "FunnelsQuery", "version": 2, "series": [{"kind": "EventsNode", "event": "a", "name": "a"}],
            "funnelsFilter": {"funnelWindowInterval": 3, "funnelWindowIntervalUnit": "day"}}}),
    );
    assert_eq!(result.outcome, Ready);
    let odd = filters(json!({"insight": "PATHS", "path_type": "$autocapture"}));
    assert_eq!(odd.outcome, KeptOnly);
    let custom = filters(
        json!({"insight": "PATHS", "include_custom_events": ["a"], "funnel_paths": "funnel_path_after_step"}),
    );
    assert_eq!(
        paths(&custom, Lossy),
        ["include_custom_events", "funnel_paths"]
    );
}

#[test]
fn current_queries() {
    let sql = json!({"kind": "HogQLQuery", "query": "select 1"});
    for (query, outcome) in [
        (sql.clone(), Ready),
        (json!({"kind": "DataTableNode", "source": sql}), Ready),
        (
            json!({"kind": "DataVisualizationNode", "source": sql, "chartSettings": {}}),
            Ready,
        ),
        (
            json!({"kind": "DataTableNode", "source": {"kind": "EventsQuery", "select": ["*"]}}),
            KeptOnly,
        ),
        (
            json!({"kind": "WebOverviewQuery", "properties": []}),
            KeptOnly,
        ),
        (
            json!({"kind": "SavedInsightNode", "shortId": "x"}),
            KeptOnly,
        ),
        (json!({"kind": "FromTheFuture"}), KeptOnly),
        (
            json!({"kind": "HogQLQuery", "query": "select 1", "connectionId": "x"}),
            KeptOnly,
        ),
        (
            json!({"kind": "HogQLQuery", "query": "select 1", "sendRawQuery": true}),
            KeptOnly,
        ),
        (json!({"kind": "HogQLQuery"}), KeptOnly),
        (json!({"kind": "InsightVizNode"}), Failed),
        (
            json!({"kind": "InsightVizNode", "source": {"kind": "TrendsQuery", "series": [], "version": 99}}),
            KeptOnly,
        ),
    ] {
        let result = convert_insight(Some(&query), None);
        assert_eq!(result.outcome, outcome, "{query}");
        assert_eq!(result.value, query, "kept as it is");
        assert_eq!(result.notes.is_empty(), outcome == Ready);
    }
    // Unknown keys next to the query and odd looks stay and are reported. The insight still
    // works.
    let odd = json!({"kind": "InsightVizNode", "foo": 1, "source": {"kind": "TrendsQuery", "version": 4,
        "series": [{"kind": "EventsNode", "event": "a"}], "trendsFilter": {"yAxisScaleType": "log2"}}});
    let result = convert_insight(Some(&odd), None);
    assert_eq!((result.outcome, &result.value), (Ready, &odd));
    let mut found = paths(&result, Unsupported);
    found.sort_unstable();
    assert_eq!(found, ["[key 0]", "source.trendsFilter.yAxisScaleType"]);

    let persons = json!({"kind": "DataTableNode", "source": {"kind": "PersonsNode", "cohort": 3, "search": "x"}});
    assert_eq!(
        convert_insight(Some(&persons), None).value["source"],
        json!({"kind": "ActorsQuery", "search": "x",
               "properties": [{"type": "cohort", "key": "id", "value": 3, "operator": "in"}]})
    );
}

#[test]
fn dashboards_and_tiles() {
    let chrome = leaf("$browser", "exact", json!("Chrome"));
    // The first two are PostHog's: test_merge_filters_by_priority.py, lines 199 and 233.
    for (stored, expected) in [
        (
            json!({"date_from": "-7d", "properties": {"type": "AND", "values": [{"type": "AND", "values": [
                {"key": "$browser", "value": "Chrome", "type": "event"}]}]}}),
            json!({"date_from": "-7d", "properties": [chrome]}),
        ),
        (
            json!({"date_from": "-7d", "properties": {"type": "AND", "values": [{"key": "$browser", "value": "Chrome", "type": "event"}]}}),
            json!({"date_from": "-7d", "properties": [chrome]}),
        ),
        (
            json!({"properties": {"$browser": "Chrome"}}),
            json!({"properties": [chrome]}),
        ),
        (
            json!({"properties": [{"type": "OR", "values": [chrome]}]}),
            json!({"properties": [chrome]}),
        ),
        (json!(null), json!({})),
        (json!({"date_from": null, "properties": []}), json!({})),
        // Three states.
        (
            json!({"filterTestAccounts": false}),
            json!({"filterTestAccounts": false}),
        ),
        (
            json!({"filter_test_accounts": "true"}),
            json!({"filterTestAccounts": true}),
        ),
        (
            json!({"interval": "week", "breakdown_filter": {"breakdown": "a", "breakdown_type": "event"}, "compareFilter": {"compare": true}}),
            json!({"interval": "week", "breakdown_filter": {"breakdown": "a", "breakdown_type": "event"}, "compareFilter": {"compare": true}}),
        ),
    ] {
        for (convert, definition) in [
            (
                convert_dashboard_filters as fn(&Value) -> Conversion,
                "DashboardFilter",
            ),
            (convert_tile_overrides, "TileFilters"),
        ] {
            let result = convert(&stored);
            assert_eq!(
                (&result.value, result.outcome),
                (&expected, Ready),
                "{stored}"
            );
            assert_eq!(errors(&result.value, definition), Vec::<String>::new());
        }
    }
    let ignore = json!({"ignoreDashboardFilters": true});
    assert_eq!(convert_tile_overrides(&ignore).value, ignore);
    let dashboard = convert_dashboard_filters(&ignore);
    assert_eq!(
        (&dashboard.value, paths(&dashboard, Changed)),
        (&json!({}), vec!["ignoreDashboardFilters"])
    );

    let or = json!({"properties": {"type": "OR", "values": [chrome, chrome]}});
    assert_eq!(convert_dashboard_filters(&or).outcome, KeptOnly);
    assert_eq!(convert_dashboard_filters(&json!("x")).outcome, Failed);
    let extra = convert_dashboard_filters(&json!({"foo": 1}));
    assert_eq!(
        (extra.outcome, paths(&extra, Unsupported)),
        (Ready, vec!["[key 0]"])
    );
}

fn groups(groups: Value) -> Conversion {
    convert_cohort(CohortRow {
        groups: Some(&groups),
        ..Default::default()
    })
}

#[test]
fn oldest_cohorts() {
    let person = |value: Value| json!({"key": "email", "value": value, "type": "person", "operator": "exact"});
    let event = |count: Option<i64>| {
        let mut leaf = json!({"type": "behavioral", "key": "$pageview", "event_type": "events", "value": "performed_event",
                              "time_value": 7, "time_interval": "day"});
        if let Some(count) = count {
            leaf["value"] = "performed_event_multiple".into();
            leaf["operator_value"] = count.into();
            leaf["operator"] = "gte".into();
        }
        leaf
    };
    let cohort = |negation: Option<bool>| {
        let mut leaf = json!({"key": "id", "value": 1, "type": "cohort"});
        if let Some(negation) = negation {
            leaf["negation"] = negation.into();
        }
        leaf
    };
    for (stored, expected) in [
        // The first seven are PostHog's own cases: TestLegacyGroupsToFilters.
        (
            json!({"properties": [{"key": "email", "value": "a", "type": "person"}]}),
            person(json!("a")),
        ),
        (
            json!({"properties": [{"key": "id", "value": 1, "type": "cohort", "operator": "in"}]}),
            cohort(None),
        ),
        (
            json!({"properties": [{"key": "id", "value": 1, "type": "cohort", "operator": "not_in"}]}),
            cohort(Some(true)),
        ),
        (
            json!({"properties": [{"key": "id", "value": 1, "type": "cohort", "operator": "in", "negation": false}]}),
            cohort(Some(false)),
        ),
        (
            json!({"properties": [{"key": "id", "value": 1, "type": "cohort", "operator": "in", "negation": true}]}),
            cohort(Some(true)),
        ),
        (
            json!({"properties": [{"key": "id", "value": 1, "type": "cohort", "operator": "not_in", "negation": false}]}),
            cohort(Some(true)),
        ),
        (
            json!({"properties": [{"key": "id", "value": 1, "type": "cohort", "operator": "not_in", "negation": true}]}),
            cohort(Some(true)),
        ),
        // `event` was written by mistake.
        (
            json!({"properties": [{"key": "email", "value": "a", "type": "event"}]}),
            person(json!("a")),
        ),
        (json!({"properties": {"email": "a"}}), person(json!("a"))),
        (json!({"event_id": "$pageview", "days": "7"}), event(None)),
        (
            json!({"event_id": "$pageview", "days": 7, "count": "3", "count_operator": "gte", "label": "x"}),
            event(Some(3)),
        ),
    ] {
        let result = groups(json!([stored]));
        // Insights refuse a cohort that says only who is not in it.
        let negated = expected["negation"] == true;
        let outcome = if negated { KeptOnly } else { Ready };
        assert_eq!(result.outcome, outcome, "{result:#?}");
        let expected = json!({"properties": {"type": "OR", "values": [{"type": "AND", "values": [expected]}]},
                              "from_legacy_groups": true});
        assert_eq!(
            result.value,
            json!({"filters": expected, "query": null}),
            "{stored}"
        );
    }
    let action = groups(json!([{"action_id": "5"}]));
    let leaf = action
        .value
        .pointer("/filters/properties/values/0/values/0")
        .unwrap();
    assert_eq!(
        (&leaf["key"], &leaf["event_type"], &leaf["time_value"]),
        (&json!(5), &json!("actions"), &json!(365))
    );

    let both =
        groups(json!([{"properties": {"a": 1}, "action_id": 5, "start_date": "2020-01-01"}]));
    assert_eq!(
        paths(&both, Lossy),
        ["groups", "groups[0]", "groups[0].start_date"]
    );
    // One bad group fails the cohort, and the stored columns come back.
    let stored = json!([{"properties": {"a": 1}}, {"days": 3}]);
    let bad = groups(stored.clone());
    assert_eq!((bad.outcome, &bad.value["groups"]), (Failed, &stored));
}

#[test]
fn current_cohorts() {
    let filters = |leaf: Value| json!({"properties": {"type": "OR", "values": [{"type": "AND", "values": [leaf]}]}});
    let convert = |stored: &Value| {
        convert_cohort(CohortRow {
            filters: Some(stored),
            ..Default::default()
        })
    };
    let behavioral = json!({"type": "behavioral", "key": "a", "value": "performed_event", "event_type": "events",
                            "time_value": 30, "time_interval": "day"});
    let with = |key: &str, value: Value| {
        let mut leaf = behavioral.clone();
        leaf[key] = value;
        leaf
    };
    let person = json!({"type": "person", "key": "a", "value": "x", "operator": "icontains"});
    for (stored, expected) in [
        (behavioral.clone(), behavioral.clone()),
        (with("bytecode", json!(["_H"])), behavioral.clone()),
        (with("time_value", json!("30")), behavioral.clone()),
        (
            json!({"type": "person", "key": "a", "value": "x", "operator": "icontains", "conditionHash": "z"}),
            person.clone(),
        ),
        (
            json!({"type": "person", "key": "a", "operator": "is_set"}),
            json!({"type": "person", "key": "a", "operator": "is_set"}),
        ),
        (
            json!({"type": "static-cohort", "key": "id", "value": "4"}),
            json!({"type": "static-cohort", "key": "id", "value": 4}),
        ),
    ] {
        let result = convert(&filters(stored.clone()));
        assert_eq!(
            (result.outcome, &result.value["filters"]),
            (Ready, &filters(expected)),
            "{stored}"
        );
    }
    let alias = with("value", json!("performed_event_multiple_times"));
    let result = convert(&filters(alias));
    assert_eq!(
        paths(&result, Unsupported),
        ["filters.properties.values[0].values[0].operator_value"]
    );
    for bad in [
        with("value", json!("performed_magic")),
        with("time_value", json!(null)),
        with(
            "event_filters",
            json!([{"type": "person", "key": "a", "value": 1}]),
        ),
        json!({"type": "person", "operator": "exact", "value": 1}),
        json!({"type": "person", "key": "a", "operator": "exact"}),
        json!({"type": "person", "key": "a", "operator": "smells_like", "value": 1}),
        json!({"type": "event", "key": "a", "operator": "exact", "value": 1}),
        json!({"type": "cohort", "key": "id", "value": "x"}),
    ] {
        assert_eq!(convert(&filters(bad.clone())).outcome, KeptOnly, "{bad}");
    }
    for empty in [
        json!({"properties": {}}),
        json!({"properties": {"type": "OR", "values": []}}),
        json!({"x": 1}),
        json!([1]),
    ] {
        assert_eq!(convert(&empty).outcome, Failed, "{empty}");
    }

    let nothing = convert_cohort(CohortRow::default());
    assert_eq!(nothing.outcome, Failed);
    let people = convert_cohort(CohortRow {
        is_static: true,
        ..Default::default()
    });
    assert_eq!(
        (people.outcome, people.value),
        (Ready, json!({"filters": null, "query": null}))
    );
    let sql = json!({"kind": "HogQLQuery", "query": "select person_id from events"});
    let query = convert_cohort(CohortRow {
        query: Some(&sql),
        ..Default::default()
    });
    assert_eq!((query.outcome, &query.value["query"]), (Ready, &sql));
    let actors = json!({"kind": "ActorsQuery"});
    assert_eq!(
        convert_cohort(CohortRow {
            query: Some(&actors),
            ..Default::default()
        })
        .outcome,
        KeptOnly
    );
}

#[test]
fn actions() {
    let step = json!({"event": "$autocapture", "text": "Go", "text_matching": "exact", "url": "/a", "url_matching": "contains"});
    // Rows of the old table: null and empty fields say nothing.
    let row = json!({"id": 1, "action_id": 2, "name": "x", "event": "$autocapture", "text": "Go", "url": "/a",
                     "url_matching": null, "selector": "", "href": null, "properties": []});
    let old = convert_action(None, std::slice::from_ref(&row));
    assert_eq!((old.outcome, &old.value), (Ready, &json!([step])));
    let current = convert_action(Some(&json!([step])), &[row]);
    assert_eq!((&current.value, current.notes.len()), (&json!([step]), 0));

    let properties = convert_action(
        Some(&json!([{"event": "a", "properties": {"b__gt": 1}}])),
        &[],
    );
    assert_eq!(
        properties.value[0]["properties"],
        json!([leaf("b", "gt", json!(1))])
    );
    let matching = convert_action(
        Some(&json!([{"event": "a", "url": "x", "url_matching": "magic"}])),
        &[],
    );
    assert_eq!(paths(&matching, Lossy), ["[0].url_matching"]);
    let empty = convert_action(Some(&json!([])), &[]);
    assert_eq!(
        (empty.outcome, paths(&empty, Unsupported)),
        (Ready, vec![""])
    );
    assert_eq!(convert_action(Some(&json!({"a": 1})), &[]).outcome, Failed);
    assert_eq!(convert_action(Some(&json!([1])), &[]).outcome, KeptOnly);
}

/// PostHog refuses these, and programs write them. Each means only one thing.
#[test]
fn other_spellings_lose_nothing() {
    let entity = json!({"id": "$pageview", "type": "events"});
    for (stored, expected) in [
        (
            json!({"kind": "RetentionQuery"}),
            json!({"kind": "RetentionQuery", "retentionFilter": {}, "version": 2}),
        ),
        (
            json!({"kind": "PathsQuery", "pathsFilter": null, "pathGroupings": []}),
            json!({"kind": "PathsQuery", "pathsFilter": {}, "pathGroupings": []}),
        ),
        (
            json!({"kind": "RetentionQuery", "version": 2, "retentionFilter": {
                "targetEntity": {"kind": "EventsNode", "event": "$pageview", "math": "dau"},
                "returning_entity": entity, "total_intervals": 7, "totalIntervals": 8}}),
            json!({"kind": "RetentionQuery", "version": 2, "retentionFilter": {
                "targetEntity": entity, "returningEntity": entity, "totalIntervals": 8}}),
        ),
    ] {
        let made = convert_insight(Some(&stored), None);
        assert_eq!(made.outcome, Ready, "{:?}", made.notes);
        assert_eq!(made.value["source"], expected);
    }
    let ready = |stored: Value| {
        let made = convert_insight(Some(&stored), None);
        assert_eq!(made.outcome, Ready, "{stored}: {:?}", made.notes);
    };
    let pages = json!([{"kind": "EventsNode", "event": "$pageview"}]);
    ready(json!({"kind": "TrendsQuery", "series": pages, "output_format": "json"}));
    ready(
        json!({"kind": "HogQLQuery", "query": "select {variables.v}",
        "variables": {"v": {"code_name": "v"}}}),
    );
    let did = json!({"type": "behavioral", "key": "a", "value": "performed_event",
        "event_type": "events", "time_value": 7, "time_interval": "day"});
    ready(json!({"kind": "TrendsQuery", "series": pages, "properties": [did]}));
    // This one asks for something, and gets it neither here nor there.
    let range = json!({"date_from": "-7d"});
    let stored = json!({"kind": "TrendsQuery", "series": pages, "date_range": range});
    let made = convert_insight(Some(&stored), None);
    assert_eq!((made.outcome, made.lost.len()), (KeptOnly, 1));
}
