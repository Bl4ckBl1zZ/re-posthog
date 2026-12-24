//! What must not become `Ready`, and what notes must not say.

use std::collections::BTreeSet;

use app_migrate::convert::{
    CohortRow, Conversion, FlagRow, NoteKind, OldForms, Outcome, convert_action, convert_cohort,
    convert_dashboard_filters, convert_flag, convert_insight, convert_tile_overrides,
};
use serde_json::{Value, json};

use crate::paths;
use crate::schema::errors;

fn insight(filters: Value) -> Conversion {
    convert_insight(None, Some(&filters))
}

fn query(query: Value) -> Conversion {
    convert_insight(Some(&query), None)
}

fn groups(groups: Value) -> Conversion {
    convert_cohort(CohortRow {
        groups: Some(&groups),
        ..Default::default()
    })
}

fn current(leaf: Value) -> Conversion {
    let filters =
        json!({"properties": {"type": "OR", "values": [{"type": "AND", "values": [leaf]}]}});
    convert_cohort(CohortRow {
        filters: Some(&filters),
        ..Default::default()
    })
}

/// The only condition of a converted cohort.
fn condition(result: &Conversion) -> &Value {
    let place = "/filters/properties/values/0/values/0";
    result.value.pointer(place).unwrap()
}

/// `KeptOnly`, with a note at this place.
#[track_caller]
fn blocked(result: &Conversion, path: &str) {
    assert_eq!(result.outcome, Outcome::KeptOnly, "{path}: {result:#?}");
    let found = paths(result, NoteKind::Unsupported);
    assert!(found.contains(&path), "{path}: {found:?}");
}

#[test]
fn static_cohorts_are_their_people() {
    let old_group = json!([{"properties": {"plan": "pro"}}]);
    let actors = json!({"kind": "ActorsQuery", "source": {"kind": "InsightActorsQuery"}});
    let none = json!(null);
    for (filters, groups, query) in [
        (&none, &none, &none),
        (&none, &json!([]), &actors),
        (&none, &json!([{}]), &none),
        (&none, &json!([{"days": 3}]), &none),
        (&none, &old_group, &none),
        (&json!({"properties": {}}), &none, &none),
        (
            &json!({"properties": {"type": "OR", "values": []}}),
            &none,
            &none,
        ),
        (&json!({"anything": 1}), &old_group, &actors),
    ] {
        let result = convert_cohort(CohortRow {
            filters: Some(filters),
            groups: Some(groups),
            query: Some(query),
            is_static: true,
        });
        assert_eq!(result.outcome, Outcome::Ready, "{result:#?}");
        // As stored, so never with `from_legacy_groups`.
        assert_eq!(result.value, json!({"filters": filters, "query": query}));
    }
}

/// `int(value)` in `Cohort.properties`, and what `hogql_cohort_query.py` refuses.
#[test]
fn numbers_in_old_groups() {
    let event = |extra: Value| {
        let mut group = json!({"event_id": "a"});
        group
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        groups(json!([group]))
    };
    for (extra, count, operator, days) in [
        (
            json!({"count": 2.7, "count_operator": "gte"}),
            json!(2),
            json!("gte"),
            365,
        ),
        (json!({"count": "2"}), json!(2), json!("eq"), 365),
        // `None` means exactly.
        (
            json!({"count": 3, "count_operator": null}),
            json!(3),
            json!("eq"),
            365,
        ),
        (
            json!({"count": "3x", "count_operator": "gte"}),
            json!(null),
            json!(null),
            365,
        ),
        (json!({"count": "2.7"}), json!(null), json!(null), 365),
        (json!({"count": -2}), json!(null), json!(null), 365),
        (
            json!({"count": 0, "count_operator": "weird"}),
            json!(null),
            json!(null),
            365,
        ),
        (json!({"days": 0}), json!(null), json!(null), 365),
        (json!({"days": "14"}), json!(null), json!(null), 14),
        (json!({"days": 2.9}), json!(null), json!(null), 2),
    ] {
        let result = event(extra.clone());
        assert_eq!(result.outcome, Outcome::Ready, "{extra}: {result:#?}");
        let leaf = condition(&result);
        let value = if count.is_null() {
            "performed_event"
        } else {
            "performed_event_multiple"
        };
        assert_eq!(leaf["value"], value, "{extra}");
        assert_eq!(
            (&leaf["operator_value"], &leaf["operator"]),
            (&count, &operator),
            "{extra}"
        );
        assert_eq!(leaf["time_value"], days, "{extra}");
    }
    let cut = event(json!({"count": 2.7}));
    assert!(paths(&cut, NoteKind::Lossy).contains(&"groups[0].count"));
    for (key, bad) in [
        ("count", json!([2])),
        ("count_operator", json!("weird")),
        ("count_operator", json!("GTE")),
        ("count_operator", json!("")),
        ("days", json!("abc")),
        ("days", json!("2.5")),
        ("days", json!("0")),
        ("days", json!(-3)),
        ("days", json!([1])),
        ("event_id", json!(["a"])),
        ("event_id", json!(5)),
        ("action_id", json!("abc")),
        ("action_id", json!([5])),
    ] {
        let mut group = json!({"event_id": "a", "count": 1});
        group[key] = bad;
        let result = groups(json!([group]));
        assert_eq!(result.outcome, Outcome::Failed, "{group}");
        let path = format!("groups[0].{key}");
        assert!(
            paths(&result, NoteKind::Unsupported).contains(&&*path),
            "{group}"
        );
    }
}

/// The `KLUDGE` in `Cohort.properties` takes each pair as it is.
#[test]
fn old_map_of_a_cohort_is_not_split() {
    let person = |key: &str, value: &str| json!({"key": key, "value": value, "type": "person", "operator": "exact"});
    for (stored, expected) in [
        (
            json!({"email__icontains": "x"}),
            json!([person("email__icontains", "x")]),
        ),
        (
            json!({"key": "x", "value": "y"}),
            json!([person("key", "x"), person("value", "y")]),
        ),
    ] {
        let result = groups(json!([{"properties": stored}]));
        assert_eq!(result.outcome, Outcome::Ready);
        assert_eq!(
            result.value.pointer("/filters/properties/values/0/values"),
            Some(&expected)
        );
    }
    let result = groups(json!([{"properties": {"key": "x", "value": "y", "type": "person"}}]));
    assert_eq!(result.outcome, Outcome::Failed);
}

#[test]
fn unreadable_event_is_not_every_event() {
    let event = |id: Value| insight(json!({"events": [{"id": id}]}));
    for id in [
        json!(["a"]),
        json!({"a": 1}),
        json!(5),
        json!(true),
        json!([]),
    ] {
        let result = event(id.clone());
        blocked(&result, "events[0].id");
        assert_ne!(
            result.value["source"]["series"][0]["event"],
            json!(null),
            "{id}"
        );
    }
    let all = event(json!(null));
    assert_eq!(
        (all.outcome, &all.value["source"]["series"][0]["event"]),
        (Outcome::Ready, &json!(null))
    );
    // Matches nothing, and must stay so.
    let nothing = event(json!(""));
    assert_eq!(
        (
            nothing.outcome,
            &nothing.value["source"]["series"][0]["event"]
        ),
        (Outcome::Ready, &json!(""))
    );
}

#[test]
fn behaviour_that_posthog_refuses() {
    let leaf = |value: &str, extra: Value| {
        let mut leaf = json!({"type": "behavioral", "key": "a", "event_type": "events", "value": value,
                              "time_value": 7, "time_interval": "day"});
        leaf.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        leaf
    };
    let sequence = json!({"seq_event": "b", "seq_event_type": "events", "seq_time_value": 1, "seq_time_interval": "day"});
    let regularly =
        json!({"operator": "gte", "operator_value": 1, "min_periods": 2, "total_periods": 3});
    let merge = |a: &Value, b: Value| {
        let mut a = a.clone();
        a.as_object_mut()
            .unwrap()
            .extend(b.as_object().unwrap().clone());
        a
    };
    let (one, many) = ("performed_event", "performed_event_multiple");
    let (then, often) = ("performed_event_sequence", "performed_event_regularly");
    for good in [
        leaf(one, json!({"operator": "bogus"})),
        leaf(one, json!({"event_type": "actions", "key": "5"})),
        leaf(
            one,
            json!({"explicit_datetime": "-7d", "time_interval": "fortnight"}),
        ),
        leaf(many, json!({"operator_value": 2})),
        leaf(many, json!({"operator_value": 2, "operator": "lt"})),
        leaf(then, sequence.clone()),
        leaf(often, regularly.clone()),
    ] {
        let result = current(good.clone());
        assert_eq!(result.outcome, Outcome::Ready, "{good}: {:?}", result.notes);
    }
    for (bad, key) in [
        (
            leaf(one, json!({"time_interval": "fortnight"})),
            "time_interval",
        ),
        (leaf(one, json!({"time_value": -1})), "time_value"),
        (
            leaf(one, json!({"event_type": "actions", "key": "abc"})),
            "key",
        ),
        (leaf(one, json!({"key": ["a"]})), "key"),
        (
            leaf(many, json!({"operator_value": 2, "operator": "bogus"})),
            "operator",
        ),
        (leaf(many, json!({"operator_value": 0})), "operator_value"),
        (
            leaf(
                then,
                merge(&sequence, json!({"seq_time_interval": "fortnight"})),
            ),
            "seq_time_interval",
        ),
        (
            leaf(then, merge(&sequence, json!({"seq_event_type": "actions"}))),
            "seq_event",
        ),
        (
            leaf(often, merge(&regularly, json!({"operator": "gt"}))),
            "operator",
        ),
        (
            leaf(often, merge(&regularly, json!({"operator": null}))),
            "operator",
        ),
        (
            leaf(often, merge(&regularly, json!({"min_periods": 4}))),
            "min_periods",
        ),
    ] {
        let result = current(bad.clone());
        blocked(
            &result,
            &format!("filters.properties.values[0].values[0].{key}"),
        );
        if bad[key].is_string() {
            assert_eq!(condition(&result)[key], bad[key], "kept as it is");
        }
    }
}

/// A group where a list has only filters: kept as it is, and said once.
#[test]
fn groups_between_filters() {
    let or = json!({"type": "OR", "values": [{"key": "a", "value": 1, "type": "event", "operator": "exact"},
                                              {"key": "b", "value": 1, "type": "event", "operator": "exact"}]});
    let stored = json!({"kind": "InsightVizNode", "source": {"kind": "TrendsQuery", "version": 4,
        "series": [{"kind": "EventsNode", "event": "a", "properties": [or]}]}});
    let result = query(stored.clone());
    blocked(&result, "source.series[0].properties[0]");
    assert_eq!(
        (&result.value, result.notes.len()),
        (&stored, 1),
        "{:?}",
        result.notes
    );

    let result = insight(json!({"events": [{"id": "a", "properties": or}]}));
    assert_eq!(
        result.value["source"]["series"][0]["properties"],
        json!([or])
    );

    let filters = json!({"properties": or});
    let result = convert_dashboard_filters(&filters);
    assert_eq!(
        (result.outcome, &result.value["properties"]),
        (Outcome::KeptOnly, &json!([or]))
    );
}

/// The converter cleans filters, and the check of the finished query does not do it again.
#[test]
fn one_note_for_one_filter() {
    let stored =
        json!({"events": [{"id": "a", "properties": [{"key": "a", "type": "group", "value": 1}]}]});
    let result = insight(stored);
    let found = paths(&result, NoteKind::Unsupported);
    assert_eq!(
        found
            .iter()
            .filter(|p| p.ends_with("properties[0]"))
            .count(),
        1,
        "{found:?}"
    );
}

/// A field that changes the numbers and cannot be read. Looks may be left out.
#[test]
fn unreadable_settings_block() {
    let with = |kind: &str, key: &str, value: &Value| {
        let mut filters = json!({"insight": kind, "events": [{"id": "a"}]});
        filters[key] = value.clone();
        insight(filters)
    };
    for (kind, key, value) in [
        ("TRENDS", "aggregation_group_type_index", json!("company")),
        ("TRENDS", "date_from", json!({"from": "-7d"})),
        ("TRENDS", "date_to", json!(["-7d"])),
        ("TRENDS", "formula", json!(["A"])),
        ("TRENDS", "interval", json!("eon")),
        ("TRENDS", "filter_test_accounts", json!("maybe")),
        ("TRENDS", "compare", json!("maybe")),
        ("TRENDS", "smoothing_intervals", json!("x")),
        ("TRENDS", "breakdown_limit", json!("x")),
        ("FUNNELS", "funnel_order_type", json!("random")),
        ("FUNNELS", "funnel_window_interval_unit", json!("eon")),
        ("FUNNELS", "funnel_window_interval", json!(-3)),
        ("FUNNELS", "funnel_window_days", json!(-3)),
        ("FUNNELS", "breakdown_attribution_type", json!("x")),
        (
            "FUNNELS",
            "breakdowns",
            json!([{"property": "a"}, {"property": "b"}, {"property": "c"}, {"property": "d"}]),
        ),
        ("RETENTION", "retention_type", json!("x")),
        ("RETENTION", "period", json!("eon")),
        ("RETENTION", "total_intervals", json!("x")),
        ("PATHS", "include_event_types", json!([["a"]])),
        ("PATHS", "step_limit", json!("x")),
    ] {
        blocked(&with(kind, key, &value), key);
    }
    let group =
        json!([{"nestedFilters": [{"id": "a", "type": "events"}, {"id": "b", "type": "events"}]}]);
    blocked(
        &insight(json!({"groups": group})),
        "source.series[0].operator",
    );
    for (kind, key, value) in [
        // `clean_display` and `_sampling_factor` leave these out as well.
        ("TRENDS", "display", json!("Nope")),
        ("TRENDS", "sampling_factor", json!("x")),
        ("TRENDS", "aggregation_axis_format", json!("x")),
        ("FUNNELS", "layout", json!("x")),
    ] {
        let result = with(kind, key, &value);
        assert_eq!(
            (result.outcome, paths(&result, NoteKind::Lossy)),
            (Outcome::Ready, vec![key])
        );
    }
}

#[test]
fn dates() {
    let noted = |date: &str| {
        let result = insight(json!({"events": [{"id": "a"}], "date_from": date}));
        assert_eq!(result.outcome, Outcome::Ready);
        assert_eq!(result.value["source"]["dateRange"]["date_from"], date);
        paths(&result, NoteKind::Unsupported) == ["source.dateRange.date_from"]
    };
    for good in [
        "-7d",
        "-24h",
        "-1q",
        "7d",
        "all",
        "dStart",
        "-1mStart",
        "-1mEnd",
        "yStart",
        "2021-01-02",
        "2021-1-2",
        "2021-01-02T10:00:00",
        "2021-01-02T10:00:00.000Z",
        "2021-01-02 10:00:00+02:00",
    ] {
        assert!(!noted(good), "{good}");
    }
    for bad in [
        "yesterday",
        "2021-13-45",
        "2021-02-30",
        "01/02/2021",
        "-7",
        "-7x",
        "2021-01-02Tnoon",
        "é",
    ] {
        assert!(noted(bad), "{bad}");
    }
    let dashboard = convert_dashboard_filters(&json!({"date_from": "yesterday"}));
    assert_eq!(paths(&dashboard, NoteKind::Unsupported), ["date_from"]);
}

#[test]
fn choices_that_follow_posthog() {
    // `_insight_type`
    let result =
        insight(json!({"insight": "FUNNELS", "shown_as": "Stickiness", "events": [{"id": "a"}]}));
    assert_eq!(result.value["source"]["kind"], "StickinessQuery");
    assert_eq!(paths(&result, NoteKind::Lossy), ["shown_as"]);
    // Migration 0149
    let result = insight(json!({"insight": "TRENDS", "shown_as": "Lifecycle"}));
    assert_eq!(result.value["source"]["kind"], "LifecycleQuery");
    // `_insight_filter`: only `false` itself.
    for (stored, expected) in [
        (json!(false), "none"),
        (json!("false"), "simple"),
        (json!(0), "simple"),
        (json!(true), "simple"),
        (json!(null), "simple"),
    ] {
        let result = insight(json!({"insight": "RETENTION", "show_mean": stored}));
        let found = &result.value["source"]["retentionFilter"]["meanRetentionCalculation"];
        assert_eq!(found, expected, "{stored}");
    }
    // `clean_property` loses the negation, so the numbers change here.
    for (operator, negation, expected, lossy) in [
        ("exact", true, "not_in", true),
        ("in", true, "not_in", true),
        ("not_in", true, "not_in", false),
        ("exact", false, "in", false),
    ] {
        let filter = json!({"key": "id", "type": "cohort", "value": 5, "operator": operator, "negation": negation});
        let result = insight(json!({"events": [{"id": "a", "properties": [filter]}]}));
        let found = &result.value["source"]["series"][0]["properties"][0];
        assert_eq!(found["operator"], expected, "{filter}");
        let place = "events[0].properties[0].operator";
        assert_eq!(
            paths(&result, NoteKind::Lossy).contains(&place),
            lossy,
            "{filter}"
        );
    }
}

#[test]
fn notes_of_flags_without_conditions() {
    let message = |filters: Value| {
        let row = FlagRow {
            filters: &filters,
            rollout_percentage: Some(50.0),
            has_encrypted_payloads: false,
            old: OldForms::default(),
        };
        let result = convert_flag(row);
        assert_eq!(result.outcome, Outcome::Ready);
        result
            .notes
            .into_iter()
            .map(|n| n.message)
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(message(json!({})).contains("off for everyone"));
    for other in [
        json!({"feature_enrollment": true}),
        json!({"holdout": {"id": 1, "exclusion_percentage": 10}}),
    ] {
        let message = message(other);
        assert!(!message.contains("off"), "{message}");
    }
}

/// Each of these was once possible to break without a failing test.
#[test]
fn checks_that_must_stay() {
    let trends = |filter: Value| {
        query(json!({"kind": "TrendsQuery", "series": [], "version": 4, "properties": [filter]}))
    };
    // The schema's `minimum`: `StickinessQuery.intervalCount` counts from 1.
    let stickiness = |count: i64| {
        let result = query(
            json!({"kind": "StickinessQuery", "series": [], "version": 4, "intervalCount": count}),
        );
        paths(&result, NoteKind::Unsupported).contains(&"source.intervalCount")
    };
    assert!(stickiness(0) && !stickiness(1));
    assert_eq!(
        trends(json!({"key": "a", "type": "event", "value": 1, "operator": "gt"})).outcome,
        Outcome::Ready
    );

    for entity in ["targetEntity", "returningEntity"] {
        let stored = json!({"kind": "RetentionQuery", "version": 2, "retentionFilter": {entity: {"type": "data_warehouse", "id": "t"}}});
        blocked(&query(stored), &format!("source.retentionFilter.{entity}"));
    }
    let sql = |key: &str, value: &str| {
        query(json!({"kind": "HogQLQuery", "query": "select 1", key: value}))
    };
    blocked(&sql("executionTarget", "managed_trino"), "connectionId");
    blocked(&sql("connectionId", "x"), "connectionId");

    let flag = |index: i64| {
        let filters = json!({"groups": [{"properties": [
            {"key": "a", "type": "group", "value": 1, "group_type_index": index}]}]});
        convert_flag(FlagRow {
            filters: &filters,
            rollout_percentage: None,
            has_encrypted_payloads: false,
            old: OldForms::default(),
        })
    };
    assert_eq!(flag(i64::from(i32::MAX)).outcome, Outcome::Ready);
    blocked(
        &flag(i64::from(i32::MAX) + 1),
        "groups[0].properties[0].group_type_index",
    );
}

/// `extra="forbid"` in `posthog/schema.py`. PostHog upgrades two old names, and nothing else.
#[test]
fn unknown_keys_in_a_query() {
    let trends = |extra: Value| {
        let mut stored = json!({"kind": "TrendsQuery", "version": 4, "series": [{"kind": "EventsNode", "event": "a"}]});
        stored
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        query(json!({"kind": "InsightVizNode", "source": stored}))
    };
    let filter = json!({"key": "a", "value": 1, "type": "event", "operator": "exact", "foo": 1});
    for (extra, path) in [
        (json!({"breakdown": {"breakdown": "a"}}), "source.breakdown"),
        (
            json!({"trendsFilter": {"compare": true}}),
            "source.trendsFilter.compare",
        ),
        (
            json!({"trendsFilter": {"smoothing_intervals": 7}}),
            "source.trendsFilter[key 0]",
        ),
        (
            json!({"trendsFilter": {"shown_as": "Stickiness"}}),
            "source.trendsFilter[key 0]",
        ),
        (
            json!({"series": [{"kind": "EventsNode", "event": "a", "foo": 2}]}),
            "source.series[0][key 1]",
        ),
        (
            json!({"properties": [filter]}),
            "source.properties[0][key 0]",
        ),
    ] {
        let result = trends(extra.clone());
        blocked(&result, path);
        // Kept, so nothing is lost.
        for (key, value) in extra.as_object().unwrap() {
            assert_eq!(&result.value["source"][key], value);
        }
    }
    // Looks, also as they were written before 2024, and null.
    for extra in [
        json!({"trendsFilter": {"show_legend": true, "aggregation_axis_format": "numeric"}}),
        json!({"trendsFilter": {"hidden_legend_indexes": [0], "decimal_places": 1}}),
        json!({"foo": null}),
    ] {
        let result = trends(extra.clone());
        assert_eq!(result.outcome, Outcome::Ready, "{extra}");
        assert!(!result.notes.is_empty(), "{extra}");
    }
    // What PostHog upgrades itself.
    for stored in [
        json!({"kind": "RetentionQuery", "retentionFilter": {"showMean": true}}),
        json!({"kind": "TrendsQuery", "series": [{"event": "a"}], "trendsFilter": {"hiddenLegendIndexes": [0]}}),
        json!({"kind": "TrendsQuery", "series": [{"event": "a"}], "trendsFilter": {"hiddenLegendIndexes": []}}),
    ] {
        let result = query(stored.clone());
        assert_eq!(result.outcome, Outcome::Ready, "{stored}: {result:?}");
    }
    // At its latest version it is not upgraded any more.
    let late =
        json!({"kind": "RetentionQuery", "version": 2, "retentionFilter": {"showMean": true}});
    blocked(&query(late), "source.retentionFilter[key 0]");
}

/// `select_aggregation`: without what it needs, the calculation is a count of events.
#[test]
fn math_without_what_it_needs() {
    for math in ["sum", "p99", "unique_group", "hogql"] {
        let old = insight(json!({"events": [{"id": "a", "math": math}]}));
        assert_eq!(paths(&old, NoteKind::Lossy), ["events[0].math"], "{math}");
        let new = query(json!({"kind": "TrendsQuery", "version": 4, "series": [
            {"kind": "EventsNode", "event": "a", "math": math},
            {"kind": "GroupNode", "operator": "OR", "nodes": [{"kind": "EventsNode", "event": "a", "math": math}]},
        ]}));
        let noted = paths(&new, NoteKind::Lossy);
        assert_eq!(
            noted,
            ["source.series[0].math", "source.series[1].nodes[0].math"]
        );
        for result in [old, new] {
            assert_eq!(result.outcome, Outcome::Ready, "{math}: {result:?}");
            assert_eq!(
                result.value["source"]["series"][0].get("math"),
                None,
                "{math}"
            );
        }
    }
    for (math, key, value) in [
        ("sum", "math_property", json!("price")),
        ("unique_group", "math_group_type_index", json!(0)),
        ("hogql", "math_hogql", json!("count()")),
    ] {
        let result = insight(json!({"events": [{"id": "a", "math": math, key: value}]}));
        assert_eq!(result.outcome, Outcome::Ready);
        assert_eq!(result.value["source"]["series"][0]["math"], math);
    }
    // An empty name is an error in PostHog, not a count.
    let old = insight(json!({"events": [{"id": "a", "math": "sum", "math_property": ""}]}));
    blocked(&old, "events[0].math");
    let node = json!({"kind": "EventsNode", "event": "a", "math": "sum", "math_property": ""});
    let new = query(json!({"kind": "TrendsQuery", "version": 4, "series": [node]}));
    blocked(&new, "source.series[0].math");
}

#[test]
fn event_filters_and_dates_in_cohorts() {
    let leaf = |value: &str, extra: Value| {
        let mut leaf = json!({"type": "behavioral", "key": "a", "event_type": "events", "value": value,
                              "time_value": 7, "time_interval": "day", "operator_value": 1});
        leaf.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        leaf
    };
    let filter = |kind: &str, key: &str, operator: &str| json!({"event_filters": [{"type": kind, "key": key, "operator": operator, "value": "x"}]});
    let (one, many) = ("performed_event", "performed_event_multiple");
    let place = "filters.properties.values[0].values[0]";
    for good in [
        leaf(one, filter("event", "a", "icontains")),
        leaf(many, filter("event", "a", "semver_gt")),
        leaf(
            many,
            json!({"event_filters": [{"type": "hogql", "key": "1 = 1"}]}),
        ),
        leaf(one, filter("element", "tag_name", "is_not")),
        leaf(one, filter("element", "text", "icontains")),
        leaf(
            one,
            json!({"event_filters": [{"type": "event", "key": "a", "operator": "is_set"}]}),
        ),
        leaf(
            one,
            json!({"explicit_datetime": "-7d", "explicit_datetime_to": "2021-01-02"}),
        ),
    ] {
        let result = current(good.clone());
        assert_eq!(result.outcome, Outcome::Ready, "{good}: {:?}", result.notes);
        assert!(paths(&result, NoteKind::Unsupported).is_empty(), "{good}");
    }
    for (bad, path) in [
        (
            leaf(one, filter("event", "a", "smells_like")),
            "event_filters[0].operator",
        ),
        (
            leaf(many, filter("event", "a", "flag_evaluates_to")),
            "event_filters[0].operator",
        ),
        (
            leaf(many, filter("element", "tag_name", "exact")),
            "event_filters[0]",
        ),
        (
            leaf(one, filter("element", "tag_name", "icontains")),
            "event_filters[0].operator",
        ),
        (
            leaf(one, filter("element", "color", "exact")),
            "event_filters[0].key",
        ),
        (
            leaf(one, filter("person", "a", "exact")),
            "event_filters[0]",
        ),
        (
            leaf(
                one,
                json!({"event_filters": [{"type": "event", "key": "a"}]}),
            ),
            "event_filters[0].value",
        ),
        (
            leaf(one, json!({"explicit_datetime": ["-7d"]})),
            "explicit_datetime",
        ),
        (
            leaf(many, json!({"explicit_datetime": 7})),
            "explicit_datetime",
        ),
        (
            leaf(
                one,
                json!({"explicit_datetime": "-7d", "explicit_datetime_to": {"a": 1}}),
            ),
            "explicit_datetime_to",
        ),
    ] {
        blocked(&current(bad), &format!("{place}.{path}"));
    }
    // An empty date is no period (`behavioral_date_range`).
    let empty = json!({"explicit_datetime": "", "time_value": null});
    blocked(&current(leaf(one, empty)), place);
    let odd = current(leaf(one, json!({"explicit_datetime": "yesterday"})));
    assert_eq!(odd.outcome, Outcome::Ready);
    let path = format!("{place}.explicit_datetime");
    assert_eq!(paths(&odd, NoteKind::Unsupported), [path.as_str()]);
}

/// The old kinds in `groups`: `expand_cohort_property` looks only at `cohort`.
#[test]
fn not_in_on_old_kinds_of_cohorts() {
    for (kind, negated) in [
        ("cohort", true),
        ("static-cohort", false),
        ("precalculated-cohort", false),
    ] {
        let condition = json!({"type": kind, "key": "id", "value": 5, "operator": "not_in"});
        let person = json!({"type": "person", "key": "a", "value": "x"});
        let result = groups(json!([{"properties": [person, condition]}]));
        assert_eq!(result.outcome, Outcome::Ready);
        let leaf = result
            .value
            .pointer("/filters/properties/values/0/values/1")
            .unwrap();
        assert_eq!(leaf["negation"] == true, negated, "{kind}");
    }
}

/// `{:?}` ends up in logs.
#[test]
fn debug_shows_no_stored_json() {
    let stored = json!({"properties": [{"key": MARK, "value": MARK}], "groups": []});
    let cohort = CohortRow {
        filters: Some(&stored),
        groups: Some(&stored),
        query: Some(&stored),
        is_static: true,
    };
    let flag = FlagRow {
        filters: &stored,
        rollout_percentage: Some(5.0),
        has_encrypted_payloads: true,
        old: OldForms::default(),
    };
    for text in [
        format!("{cohort:?}"),
        format!("{flag:?}"),
        format!("{:#?}", convert_flag(flag)),
        format!("{:?}", convert_cohort(cohort)),
    ] {
        assert!(!text.contains(MARK), "{text}");
    }
    let shown = format!("{:?}", convert_flag(flag));
    assert!(
        shown.contains("Ready") && shown.contains("properties"),
        "{shown}"
    );
}

/// More checks that could once be broken without a failing test.
#[test]
fn checks_that_must_stay_too() {
    let leaf = |extra: Value| {
        let mut leaf = json!({"type": "behavioral", "key": "a", "event_type": "events", "time_value": 1, "time_interval": "day",
            "value": "performed_event_regularly", "operator": "gte", "operator_value": 1, "min_periods": 3, "total_periods": 3,
            "seq_event": "b", "seq_event_type": "events", "seq_time_value": 1, "seq_time_interval": "day"});
        leaf.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        current(leaf)
    };
    // As often as there are periods.
    assert_eq!(leaf(json!({})).outcome, Outcome::Ready);
    let sequence =
        |of: &str| leaf(json!({"value": "performed_event_sequence", "seq_event_type": of}));
    assert_eq!(sequence("events").outcome, Outcome::Ready);
    let place = "filters.properties.values[0].values[0].seq_event";
    blocked(&sequence("pageviews"), place);
    for key in ["funnel_from_step", "funnel_to_step"] {
        blocked(&insight(json!({"insight": "FUNNELS", key: "x"})), key);
    }
    blocked(
        &convert_dashboard_filters(&json!({"metricVariables": "x"})),
        "metricVariables",
    );
}

const MARK: &str = "someone@example.com";

/// All copies of `value` in which one text, or one key, is `MARK`.
fn planted(value: &Value) -> Vec<Value> {
    match value {
        Value::String(text) => {
            // JSON in a string has places of its own.
            let inner = serde_json::from_str::<Value>(text)
                .ok()
                .filter(|v| v.is_object() || v.is_array());
            let inner = inner.iter().flat_map(planted).map(|v| v.to_string().into());
            inner.chain([MARK.into()]).collect()
        }
        Value::Array(items) => {
            let mut result = Vec::new();
            for i in 0..items.len() {
                for new in planted(&items[i]) {
                    let mut copy = items.clone();
                    copy[i] = new;
                    result.push(copy.into());
                }
            }
            result
        }
        Value::Object(map) => {
            let mut result = Vec::new();
            for (key, inner) in map {
                for new in planted(inner) {
                    let mut copy = map.clone();
                    copy[key] = new;
                    result.push(copy.into());
                }
                let mut copy = map.clone();
                let inner = copy.remove(key).unwrap();
                copy.insert(MARK.into(), inner.clone());
                result.push(copy.into());
                // Next to all others, with a value that has a shape of its own.
                for extra in [
                    inner,
                    json!({"kind": "TrendsQuery", "version": 1}),
                    json!({"a": [MARK]}),
                ] {
                    let mut copy = map.clone();
                    copy.insert(MARK.into(), extra);
                    result.push(copy.into());
                }
            }
            result
        }
        _ => vec![json!(MARK), json!([MARK]), json!({MARK: MARK})],
    }
}

/// A stored word can be a name or an e-mail address, wherever it stands.
#[test]
fn notes_hold_no_stored_words() {
    let filter = json!({"key": "email", "value": ["x"], "type": "event", "operator": "exact", "negation": false});
    let cohort = json!({"key": "id", "value": 5, "type": "cohort", "operator": "exact"});
    let entity = json!({"id": "a", "type": "events", "order": 0, "name": "n", "custom_name": "c", "math": "sum",
        "math_property": "p", "math_hogql": "h", "math_group_type_index": 0, "properties": [filter, cohort]});
    let legacy = json!({
        "insight": "TRENDS", "shown_as": "Volume", "events": [entity], "actions": [{"id": 1, "math": "total"}],
        "groups": [{"operator": "OR", "nestedFilters": [entity]}], "properties": {"email__icontains": "x"},
        "date_from": "-7d", "date_to": "2021-01-01", "interval": "day", "breakdown": "a", "breakdown_type": "event",
        "breakdowns": [{"property": "a", "type": "event", "normalize_url": true}], "compare": true, "formula": "A",
        "display": "ActionsPie", "hidden_legend_keys": {"0": true}, "aggregation_axis_format": "numeric",
        "exclusions": [{"id": "a", "type": "events", "funnel_from_step": 0, "funnel_to_step": 1}],
        "funnel_order_type": "strict", "funnel_window_interval": 3, "funnel_window_interval_unit": "day",
        "retention_type": "retention_recurring", "period": "Week", "target_entity": {"id": "a", "type": "events"},
        "include_event_types": ["$screen"], "path_type": "$screen", "funnel_paths": "funnel_path_after_step",
        "funnel_filter": {"events": [{"id": "a"}], "funnel_step": 1}, "toggledLifecycles": ["new"], "x": 1,
    });
    let current_query = json!({"kind": "InsightVizNode", "source": {"kind": "TrendsQuery", "version": 1,
        "series": [{"kind": "EventsNode", "event": "a", "math": "total", "properties": [filter, cohort]},
                   {"kind": "GroupNode", "operator": "OR", "nodes": [{"kind": "ActionsNode", "id": 1}]}],
        "properties": {"type": "AND", "values": [{"type": "OR", "values": [filter]}]},
        "dateRange": {"date_from": "-7d"}, "interval": "day",
        "breakdownFilter": {"breakdown": "a", "breakdown_type": "event"},
        "trendsFilter": {"display": "ActionsPie", "hiddenLegendIndexes": [0], "resultCustomizationBy": "value",
            "resultCustomizations": {"{\"series\":0}": {"assignmentBy": "value", "color": "preset-1", "hidden": true}}}}});
    let sql = json!({"kind": "DataVisualizationNode", "source": {"kind": "HogQLQuery", "query": "select 1",
        "values": {"a": 1}, "variables": {"id": {"code_name": "a", "variableId": "b", "value": 1}}},
        "tableSettings": {"columns": [{"column": "a", "settings": {"formatting": {"prefix": "p"}}}]}});
    let tree = json!({"type": "OR", "values": [{"type": "AND", "values": [
        {"type": "person", "key": "email", "value": ["x"], "operator": "icontains", "negation": false},
        {"type": "cohort", "key": "id", "value": 5, "operator": "not_in"},
        {"type": "behavioral", "key": "a", "value": "performed_event_multiple", "event_type": "events", "operator": "gte",
         "operator_value": 1, "time_value": 7, "time_interval": "day", "event_filters": [filter]}]}]});
    let group = json!([{"properties": {"plan": "pro"}}, {"properties": [filter]},
        {"event_id": "a", "count": 1, "count_operator": "gte", "days": 7, "label": "l", "start_date": "2021-01-01"}]);
    let flag = json!({"groups": [{"properties": [
            {"key": "email", "type": "person", "value": "x", "operator": "exact"}, {"key": "id", "type": "cohort", "value": 5}],
            "rollout_percentage": 50, "variant": "a", "description": "d"}],
        "multivariate": {"variants": [{"key": "a", "name": "n", "rollout_percentage": 100}]},
        "payloads": {"a": "{\"b\": 1}"}, "holdout": {"id": 1, "exclusion_percentage": 5}, "feature_enrollment": true,
        "holdout_groups": [{"variant": "holdout-1"}], "super_groups": [{"properties": [{"key": "k"}]}], "properties": {"a": 1}});
    let steps = json!([{"event": "a", "text": "t", "text_matching": "exact", "url": "/", "url_matching": "contains",
        "selector": "s", "tag_name": "a", "href": "/", "properties": [filter]}]);
    let dashboard = json!({"date_from": "-7d", "properties": [filter, tree], "interval": "day", "metricVariables": {"a": 1},
        "breakdown_filter": {"breakdown": "a", "breakdown_type": "event"}, "filter_test_accounts": true,
        "variables": {"id": {"code_name": "a", "variableId": "b", "value": 1}}});

    let mut leaks = BTreeSet::new();
    let mut count = 0;
    let mut check = |name: &str, stored: &Value, convert: &dyn Fn(&Value) -> Conversion| {
        for changed in planted(stored) {
            count += 1;
            for note in convert(&changed).notes {
                if note.path.contains(MARK) || note.message.contains(MARK) {
                    leaks.insert(format!("{name}: {} {}", note.path, note.message));
                }
            }
        }
    };
    for kind in [
        "TRENDS",
        "FUNNELS",
        "RETENTION",
        "PATHS",
        "STICKINESS",
        "LIFECYCLE",
    ] {
        let mut legacy = legacy.clone();
        legacy["insight"] = kind.into();
        check(kind, &legacy, &|v| insight(v.clone()));
    }
    check("query", &current_query, &|v| query(v.clone()));
    check("sql", &sql, &|v| query(v.clone()));
    let as_filters = |v: &Value| {
        convert_cohort(CohortRow {
            filters: Some(v),
            ..Default::default()
        })
    };
    check(
        "cohort",
        &json!({"properties": tree, "filterTestAccounts": true, "x": 1}),
        &as_filters,
    );
    check("groups", &group, &|v| groups(v.clone()));
    let as_flag = |v: &Value| {
        convert_flag(FlagRow {
            filters: v,
            rollout_percentage: Some(5.0),
            has_encrypted_payloads: false,
            old: OldForms::default(),
        })
    };
    check("flag", &flag, &as_flag);
    check("action", &steps, &|v| convert_action(Some(v), &[]));
    check("dashboard", &dashboard, &convert_dashboard_filters);
    check("tile", &dashboard, &convert_tile_overrides);
    assert!(count > 2000, "{count}");
    assert!(leaks.is_empty(), "{leaks:#?}");
}

/// A random test has found that `null` stayed in the list without a note.
#[test]
fn empty_filters_in_a_new_query_are_left_out() {
    let wrapped = |source: Value| json!({"kind": "InsightVizNode", "source": source});
    let result = query(wrapped(json!({
        "kind": "RetentionQuery", "properties": [null], "retentionFilter": {}, "version": 2,
    })));
    assert_eq!(result.outcome, Outcome::Ready, "{result:#?}");
    assert_eq!(result.value["source"]["properties"], json!([]));
    let changed = paths(&result, NoteKind::Changed);
    assert!(changed.contains(&"source.properties[0]"), "{changed:?}");
    assert_eq!(
        errors(&result.value, "InsightVizNode"),
        Vec::<String>::new()
    );

    // Every list of filters, with the two forms of an empty one around a real one.
    let filter = json!({"key": "plan", "value": "pro", "operator": "exact", "type": "event"});
    let list = json!([null, filter, {}, {"key": null, "value": null}]);
    let group = json!({"type": "AND", "values": [{"type": "OR", "values": list}]});
    let node = json!({"kind": "EventsNode", "event": "a", "properties": list,
        "fixedProperties": list});
    let of = |kind: &str, more: Value| {
        let mut source = json!({"kind": kind, "properties": list});
        for (key, value) in more.as_object().into_iter().flatten() {
            source[key] = value.clone();
        }
        wrapped(source)
    };
    for (stored, places) in [
        (
            of("TrendsQuery", json!({"series": [node]})),
            &[
                "properties",
                "series[0].properties",
                "series[0].fixedProperties",
            ][..],
        ),
        (
            of(
                "TrendsQuery",
                json!({"series": [node], "properties": group}),
            ),
            &["properties.values[0].values", "series[0].properties"],
        ),
        (
            of("FunnelsQuery", json!({"series": [node]})),
            &["properties", "series[0].properties"],
        ),
        (
            of("StickinessQuery", json!({"series": [node]})),
            &["properties", "series[0].properties"],
        ),
        (
            of("LifecycleQuery", json!({"series": [node]})),
            &["properties", "series[0].properties"],
        ),
        (
            of("PathsQuery", json!({"pathsFilter": {}})),
            &["properties"],
        ),
        (
            of(
                "RetentionQuery",
                json!({"retentionFilter": {"targetEntity": {
                "id": "a", "type": "events", "properties": list}}}),
            ),
            &["properties", "retentionFilter.targetEntity.properties"],
        ),
        (
            json!({"kind": "DataVisualizationNode", "source": {"kind": "HogQLQuery",
                "query": "select 1", "filters": {"properties": list}}}),
            &["filters.properties"],
        ),
    ] {
        let result = query(stored);
        let changed = paths(&result, NoteKind::Changed);
        for place in places {
            // Named by the place where it was stored.
            for n in [0, 2, 3] {
                let path = format!("source.{place}[{n}]");
                assert!(changed.contains(&&*path), "{path}: {changed:?}");
            }
            let place = place.replace('[', ".").replace(']', "").replace('.', "/");
            let left = result.value.pointer(&format!("/source/{place}"));
            assert_eq!(left, Some(&json!([filter])), "{place}: {result:#?}");
        }
        let kind = result.value["kind"].as_str().unwrap();
        assert_eq!(errors(&result.value, kind), Vec::<String>::new());
    }

    // Nothing but a filter is left out like that.
    let trends = |more: Value| of("TrendsQuery", more);
    blocked(
        &query(trends(json!({"series": [null]}))),
        "source.series[0]",
    );
    let breakdown = json!({"series": [node], "breakdownFilter": {"breakdowns": [null]}});
    let result = query(trends(breakdown));
    blocked(&result, "source.breakdownFilter.breakdowns[0]");
    for leaf in [json!(null), json!({})] {
        assert_eq!(current(leaf).outcome, Outcome::KeptOnly);
    }
}
