//! Insights: `posthog_dashboarditem.query` (current) and `.filters` (legacy).

use serde_json::{Map, Value, json};

use super::fields::{Fields, is_blank, put, to_bool, to_int, unpack, unpack_noted};
use super::nodes::enum_values;
use super::properties::{entity, global};
use super::upgrade::{inspect, plain_count, upgrade};
use super::{Conversion, Notes, deep_failure, too_deep};

/// Kinds that belong inside an `InsightVizNode`.
const INSIGHT_QUERIES: &[&str] = &[
    "TrendsQuery",
    "FunnelsQuery",
    "RetentionQuery",
    "PathsQuery",
    "StickinessQuery",
    "LifecycleQuery",
];

/// Legacy keys that describe the page around an insight or one open dialog, not the
/// insight. PostHog's converter ignored them without a word.
const NO_EFFECT: &[&str] = &[
    "new_entity",
    "entity_id",
    "entityId",
    "entity_type",
    "entity_math",
    "from_dashboard",
    "migrated_at",
    "client_query_id",
    "refresh",
    "offset",
    "limit",
    "breakdown_value",
    "stickiness_days",
    "selected_interval",
    "selectedDate",
    "funnel_id",
    "funnel_step",
    "funnel_custom_steps",
    "funnel_step_breakdown",
    "funnel_correlation_type",
    "funnel_correlation_names",
    "funnel_correlation_exclude_names",
    "funnel_correlation_event_names",
    "funnel_correlation_exclude_event_names",
    "funnel_correlation_event_exclude_property_names",
    "funnel_correlation_property_values",
    "funnel_correlation_person_entity",
    "funnel_correlation_person_converted",
    "funnel_correlation_person_limit",
    "funnel_correlation_person_offset",
    "entrance_period_start",
    "drop_off",
    "path_start_key",
    "path_end_key",
    "path_dropoff_key",
];

/// Keys that belong to one kind of insight and stayed when the user changed the kind.
const OTHER_KINDS: &[&str] = &[
    "interval",
    "display",
    "shown_as",
    "session",
    "formula",
    "compare",
    "compare_to",
    "smoothing_intervals",
    "show_legend",
    "hidden_legend_keys",
    "show_values_on_series",
    "breakdown",
    "breakdown_type",
    "breakdowns",
    "breakdown_limit",
    "breakdown_normalize_url",
    "breakdown_group_type_index",
    "breakdown_hide_other_aggregation",
    "breakdown_histogram_bin_count",
    "breakdown_attribution_type",
    "breakdown_attribution_value",
    "aggregation_axis_format",
    "aggregation_axis_prefix",
    "aggregation_axis_postfix",
    "events",
    "actions",
    "data_warehouse",
    "groups",
    "layout",
    "exclusions",
    "bin_count",
    "funnel_viz_type",
    "funnel_order_type",
    "funnel_window_days",
    "funnel_window_interval",
    "funnel_window_interval_unit",
    "funnel_step_reference",
    "funnel_from_step",
    "funnel_to_step",
    "funnel_aggregate_by_hogql",
    "funnel_paths",
    "funnel_filter",
    "retention_type",
    "retention_reference",
    "total_intervals",
    "returning_entity",
    "target_entity",
    "period",
    "path_type",
    "include_event_types",
    "start_point",
    "end_point",
    "step_limit",
    "edge_limit",
    "exclude_events",
    "path_groupings",
    "toggledLifecycles",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Trends,
    Funnels,
    Retention,
    Paths,
    Stickiness,
    Lifecycle,
}

/// Converts an insight. A `query` with a `kind` wins and `filters` is then ignored, as
/// in PostHog. The result is always a complete query, ready for the `query` column.
pub fn convert_insight(query: Option<&Value>, filters: Option<&Value>) -> Conversion {
    if [query, filters].into_iter().flatten().any(too_deep) {
        return deep_failure();
    }
    let mut notes = Notes::default();
    // Keeps the column that was read, so that nothing is lost when this fails.
    let original = || {
        query
            .filter(|q| !is_blank(q))
            .or(filters)
            .cloned()
            .unwrap_or_default()
    };
    let query = query
        .cloned()
        .map(|q| unpack_noted(q, "query", &mut notes))
        .filter(|q| !is_blank(q));

    let mut result = if let Some(query) = query {
        if query.get("kind").is_none_or(is_blank) {
            if filters.is_some_and(|f| !is_blank(f)) {
                notes.lossy("query", "has no kind, `filters` used instead");
            } else {
                notes.fail("query", "a query without a kind");
                return notes.finish(Value::Null, original);
            }
            None
        } else {
            Some(query)
        }
    } else {
        None
    };

    let query_was_legacy = result.is_none();
    if query_was_legacy {
        let filters = filters
            .cloned()
            .map(|f| unpack_noted(f, "filters", &mut notes));
        result = match filters {
            Some(Value::Object(map)) if !map.is_empty() => legacy(map, "", &mut notes)
                .map(|source| json!({"kind": "InsightVizNode", "source": source})),
            None | Some(Value::Object(_) | Value::Null) => {
                notes.fail("", "an empty insight, there is no query to convert");
                None
            }
            Some(_) => {
                notes.fail("filters", "not an object");
                None
            }
        };
    }
    let Some(mut result) = result else {
        return notes.finish(Value::Null, original);
    };

    // The conversion has cleaned the property filters.
    let cleaned = query_was_legacy;
    persons_node(&mut result, &mut notes);
    upgrade(&mut result, "", &mut notes);
    if result["kind"]
        .as_str()
        .is_some_and(|k| INSIGHT_QUERIES.contains(&k))
    {
        // The migration 0545 stored every converted query inside this node.
        notes.changed("", "put into an `InsightVizNode`");
        result = json!({"kind": "InsightVizNode", "source": result});
    }
    inspect(&mut result, "", cleaned, &mut notes);
    notes.finish(result, original)
}

/// `PersonsNode` became `ActorsQuery` in migration 0459.
fn persons_node(query: &mut Value, notes: &mut Notes) {
    if query["kind"] != "DataTableNode" || query["source"]["kind"] != "PersonsNode" {
        return;
    }
    let Value::Object(source) = query["source"].take() else {
        return;
    };
    let mut fields = Fields::new(source, "source");
    let mut actors = Map::new();
    fields.take("kind");
    actors.insert("kind".into(), "ActorsQuery".into());
    let mut properties = fields.list(notes, "properties").unwrap_or_default();
    if let Some(cohort) = fields.int(notes, "cohort") {
        properties.push(json!({"type": "cohort", "key": "id", "value": cohort, "operator": "in"}));
    }
    actors.insert("properties".into(), properties.into());
    for key in ["search", "fixedProperties", "limit", "offset"] {
        put(&mut actors, key, fields.take(key));
    }
    fields.finish(notes, &["distinctId", "response"]);
    query["source"] = actors.into();
    notes.changed("source.kind", "`PersonsNode` is now `ActorsQuery`");
}

fn kind_of(fields: &mut Fields, notes: &mut Notes) -> Option<Kind> {
    let stored = fields.take("insight");
    // `InsightMixin.insight`: trends if missing, and in any case.
    let name = match &stored {
        None => "TRENDS".to_owned(),
        Some(v) => v.as_str().unwrap_or_default().to_ascii_uppercase(),
    };
    if stored.as_ref().is_some_and(|s| *s != *name) {
        notes.changed(&fields.at("insight"), "written in capitals");
    }
    let shown_as = fields.text(notes, "shown_as").unwrap_or_default();
    let path = fields.at("shown_as");
    let kind = match name.as_str() {
        // `_insight_type` in `filter_to_query`, whatever `insight` says.
        _ if shown_as == "Stickiness" => {
            if name == "TRENDS" {
                notes.changed(&path, "a stickiness insight");
            } else if name != "STICKINESS" {
                let message = "a stickiness insight, as in PostHog's converter, although \
                               `insight` says something else";
                notes.lossy(&path, message);
            }
            Kind::Stickiness
        }
        // Migration 0149.
        "TRENDS" if shown_as == "Lifecycle" => {
            notes.changed(&path, "a lifecycle insight");
            Kind::Lifecycle
        }
        "TRENDS" => Kind::Trends,
        "SESSIONS" => {
            let message = "the sessions insight does not exist any more, shown as trends";
            notes.lossy(&fields.at("insight"), message);
            Kind::Trends
        }
        "FUNNELS" => Kind::Funnels,
        "RETENTION" => Kind::Retention,
        "PATHS" => Kind::Paths,
        "STICKINESS" => Kind::Stickiness,
        "LIFECYCLE" => Kind::Lifecycle,
        _ => {
            notes.fail(&fields.at("insight"), "unknown kind of insight");
            return None;
        }
    };
    let expected = match kind {
        Kind::Stickiness => "Stickiness",
        Kind::Lifecycle => "Lifecycle",
        _ => "Volume",
    };
    if !shown_as.is_empty() && shown_as != expected {
        notes.changed(&path, "left out, `insight` decides the kind");
    }
    Some(kind)
}

/// Converts legacy `filters` to a query node of version 1.
fn legacy(map: Map<String, Value>, path: &str, notes: &mut Notes) -> Option<Value> {
    let mut fields = Fields::new(map, path);
    let f = &mut fields;
    let kind = kind_of(f, notes)?;
    let mut query = Map::new();
    let name = match kind {
        Kind::Trends => "TrendsQuery",
        Kind::Funnels => "FunnelsQuery",
        Kind::Retention => "RetentionQuery",
        Kind::Paths => "PathsQuery",
        Kind::Stickiness => "StickinessQuery",
        Kind::Lifecycle => "LifecycleQuery",
    };
    query.insert("kind".into(), name.into());

    // A missing date means the last 7 days, before and now, so it stays missing.
    let mut dates = Map::new();
    put(&mut dates, "date_from", f.text(notes, "date_from"));
    put(&mut dates, "date_to", f.text(notes, "date_to"));
    put(&mut dates, "explicitDate", f.bool(notes, "explicit_date"));
    put_map(&mut query, "dateRange", dates);

    let properties = f.take("properties");
    put(
        &mut query,
        "properties",
        global(properties, &f.at("properties"), notes),
    );
    put(
        &mut query,
        "filterTestAccounts",
        f.bool(notes, "filter_test_accounts"),
    );
    put(
        &mut query,
        "samplingFactor",
        f.number(notes, "sampling_factor"),
    );

    if !matches!(kind, Kind::Retention | Kind::Paths) {
        if f.peek("interval").is_some_and(|i| i == "minute") {
            f.take("interval");
            notes.changed(&f.at("interval"), "`minute` became `hour`, as in PostHog");
            query.insert("interval".into(), "hour".into());
        }
        put(
            &mut query,
            "interval",
            f.word(notes, "interval", &enum_values("IntervalType")),
        );
        query.insert("series".into(), series(f, kind, notes).into());
    }
    if kind == Kind::Stickiness {
        // `StickinessQuery` has no such field and the old one ignored it.
        if f.take("aggregation_group_type_index").is_some() {
            notes.changed(
                &f.at("aggregation_group_type_index"),
                "left out, it has no effect here",
            );
        }
    } else {
        let index = f.int(notes, "aggregation_group_type_index");
        put(&mut query, "aggregation_group_type_index", index);
    }
    if matches!(kind, Kind::Trends | Kind::Funnels) {
        put_map(&mut query, "breakdownFilter", breakdown(f, kind, notes));
    }
    if matches!(kind, Kind::Trends | Kind::Stickiness) {
        let mut compare = Map::new();
        put(&mut compare, "compare", f.bool(notes, "compare"));
        put(&mut compare, "compare_to", f.text(notes, "compare_to"));
        put_map(&mut query, "compareFilter", compare);
    }

    match kind {
        Kind::Trends => put_map(&mut query, "trendsFilter", trends(f, notes)),
        Kind::Funnels => put_map(&mut query, "funnelsFilter", funnels(f, notes)),
        Kind::Stickiness => put_map(&mut query, "stickinessFilter", stickiness(f, notes)),
        Kind::Lifecycle => put_map(&mut query, "lifecycleFilter", lifecycle(f, notes)),
        // The schema requires these two, also when empty.
        Kind::Retention => {
            query.insert("retentionFilter".into(), retention(f, notes).into());
        }
        Kind::Paths => {
            query.insert("pathsFilter".into(), paths(f, notes).into());
            put(&mut query, "funnelPathsFilter", funnel_paths(f, notes));
        }
    }

    let mut ignored = NO_EFFECT.to_vec();
    if f.peek("breakdown").is_some() && kind == Kind::Retention {
        notes.lossy(
            &f.at("breakdown"),
            "breakdowns of a legacy retention insight are not converted",
        );
        f.take("breakdown");
    }
    ignored.extend(OTHER_KINDS);
    fields.finish(notes, &ignored);
    Some(query.into())
}

fn put_map(query: &mut Map<String, Value>, key: &str, map: Map<String, Value>) {
    if !map.is_empty() {
        query.insert(key.into(), map.into());
    }
}

/// Template variables such as `{SIGNED_UP}` were stored by mistake.
fn is_variable(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.starts_with('{') && s.ends_with('}'))
}

fn series(f: &mut Fields, kind: Kind, notes: &mut Notes) -> Vec<Value> {
    let mut nodes = Vec::new();
    // This order decides between entries with the same `order` (`filter_to_query`).
    for (key, entity_type) in [
        ("actions", "actions"),
        ("events", "events"),
        ("data_warehouse", "data_warehouse"),
        ("groups", "groups"),
    ] {
        let path = f.at(key);
        for (i, item) in f
            .list(notes, key)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
        {
            let path = format!("{path}[{i}]");
            let Value::Object(map) = item else {
                if is_variable(&item) {
                    notes.lossy(
                        &path,
                        "a template variable that was never filled in, left out",
                    );
                } else {
                    notes.block(&path, "not an event or action");
                }
                continue;
            };
            let order = map
                .get("order")
                .and_then(to_int)
                .filter(|o| *o != 0)
                .unwrap_or(-1);
            let mut entity = Fields::new(map, &path);
            if let Some(node) = series_node(&mut entity, entity_type, kind, notes) {
                nodes.push((order, node));
            }
            entity.finish(notes, ENTITY_NO_EFFECT);
        }
    }
    nodes.sort_by_key(|(order, _)| *order);
    nodes.into_iter().map(|(_, node)| node).collect()
}

const ENTITY_NO_EFFECT: &[&str] = &[
    "type",
    "order",
    "index",
    "uuid",
    "days",
    "math",
    "math_property",
    "math_property_type",
    "math_hogql",
    "math_group_type_index",
    "math_property_revenue_currency",
    "optionalInFunnel",
    "selector",
    "tag_name",
    "text",
    "href",
    "url",
];

fn series_node(f: &mut Fields, entity_type: &str, kind: Kind, notes: &mut Notes) -> Option<Value> {
    // Where the entry stands decides, not what it says about itself.
    f.take("type");
    f.take("order");
    let mut node = Map::new();
    match entity_type {
        "actions" => {
            let path = f.at("id");
            let Some(id) = f.take("id") else {
                notes.lossy(&path, "an action without an id, left out");
                return None;
            };
            node.insert("kind".into(), "ActionsNode".into());
            match to_int(&id) {
                Some(number) => {
                    if id != number {
                        notes.changed(&path, "stored as another type, now a whole number");
                    }
                    node.insert("id".into(), number.into());
                }
                // The check of the finished query says that this is not a number.
                None => {
                    node.insert("id".into(), id);
                }
            }
        }
        "events" => {
            node.insert("kind".into(), "EventsNode".into());
            // No id means all events. An empty one matches nothing (`_get_event_expr`).
            let id = f.raw("id").unwrap_or_default();
            if !id.is_null() && !id.is_string() {
                notes.block(&f.at("id"), "not the name of an event");
            }
            node.insert("event".into(), id);
        }
        "data_warehouse" => {
            let (name, fields): (_, &[&str]) = match kind {
                Kind::Funnels => (
                    "FunnelsDataWarehouseNode",
                    &[
                        "id_field",
                        "aggregation_target_field",
                        "timestamp_field",
                        "table_name",
                    ],
                ),
                Kind::Lifecycle => (
                    "LifecycleDataWarehouseNode",
                    &[
                        "aggregation_target_field",
                        "created_at_field",
                        "timestamp_field",
                        "table_name",
                    ],
                ),
                _ => (
                    "DataWarehouseNode",
                    &[
                        "id_field",
                        "distinct_id_field",
                        "timestamp_field",
                        "table_name",
                    ],
                ),
            };
            node.insert("kind".into(), name.into());
            put(&mut node, "id", f.text(notes, "id"));
            for key in fields {
                put(&mut node, key, f.text(notes, key));
            }
        }
        _ => {
            if !matches!(kind, Kind::Trends | Kind::Funnels) {
                notes.block(
                    &f.at("nestedFilters"),
                    "event groups are not possible in this kind of insight",
                );
            }
            node.insert("kind".into(), "GroupNode".into());
            f.take("id");
            // The check of the finished query blocks a missing one.
            put(
                &mut node,
                "operator",
                f.word(notes, "operator", &["AND", "OR"]),
            );
            let path = f.at("nestedFilters");
            let mut nodes = Vec::new();
            for (i, item) in f
                .list(notes, "nestedFilters")
                .unwrap_or_default()
                .into_iter()
                .enumerate()
            {
                let path = format!("{path}[{i}]");
                let Value::Object(map) = item else {
                    notes.block(&path, "not an event or action");
                    continue;
                };
                let inner = match map.get("type").and_then(Value::as_str) {
                    Some("actions") => "actions",
                    Some("data_warehouse") => "data_warehouse",
                    Some("groups") => {
                        notes.block(&path, "a group inside a group");
                        continue;
                    }
                    _ => "events",
                };
                let mut entity = Fields::new(map, &path);
                nodes.extend(series_node(&mut entity, inner, kind, notes));
                entity.finish(notes, ENTITY_NO_EFFECT);
            }
            node.insert("nodes".into(), nodes.into());
        }
    }
    let name = f.text(notes, "name");
    // `Entity.__init__` names an event after itself.
    let name = name.or_else(|| match (entity_type, node.get("event")) {
        ("events", Some(Value::String(event))) => Some(event.clone()),
        ("events", _) => Some("All events".into()),
        _ => None,
    });
    put(&mut node, "name", name);
    let custom = f.text(notes, "custom_name").map(|n| n.trim().to_owned());
    put(&mut node, "custom_name", custom.filter(|n| !n.is_empty()));
    let raw = f.take("properties");
    put(
        &mut node,
        "properties",
        entity(raw, "event", &f.at("properties"), notes),
    );
    if f.take("negation")
        .is_some_and(|n| to_bool(&n) != Some(false))
    {
        notes.block(&f.at("negation"), "a negated event has no current form");
    }
    math(f, kind, &mut node, notes);
    Some(node.into())
}

/// `MathAvailability` in `filter_to_query`.
fn math(f: &mut Fields, kind: Kind, node: &mut Map<String, Value>, notes: &mut Notes) {
    match kind {
        Kind::Trends => {
            if let Some(math) = f.take("math") {
                node.insert("math".into(), math);
            }
            if f.is_empty_text("math_property") {
                // Not the same as a missing one, see `plain_count`.
                node.insert("math_property".into(), "".into());
            }
            put(node, "math_property", f.text(notes, "math_property"));
            put(
                node,
                "math_property_type",
                f.text(notes, "math_property_type"),
            );
            put(node, "math_hogql", f.text(notes, "math_hogql"));
            put(
                node,
                "math_group_type_index",
                f.int(notes, "math_group_type_index"),
            );
            let currency = f.take("math_property_revenue_currency");
            put(node, "math_property_revenue_currency", currency);
            plain_count(node, &f.at("math"), notes);
        }
        Kind::Funnels => {
            let kept = ["first_time_for_user", "first_time_for_user_with_filters"];
            if f.peek("math")
                .and_then(Value::as_str)
                .is_some_and(|m| kept.contains(&m))
            {
                put(node, "math", f.take("math"));
            } else if f.peek("math").is_some_and(|m| m == "total") {
                f.take("math");
            }
            if f.bool(notes, "optionalInFunnel") == Some(true) {
                node.insert("optionalInFunnel".into(), true.into());
            }
        }
        Kind::Stickiness => {
            let stored = f.take("math");
            let actors = [
                "dau",
                "weekly_active",
                "monthly_active",
                "unique_group",
                "hogql",
            ];
            if let Some(math) = stored
                .as_ref()
                .and_then(Value::as_str)
                .filter(|m| actors.contains(m))
            {
                node.insert("math".into(), math.into());
                put(node, "math_hogql", f.text(notes, "math_hogql"));
                put(
                    node,
                    "math_group_type_index",
                    f.int(notes, "math_group_type_index"),
                );
            } else {
                if stored.is_some_and(|m| m != "total") {
                    notes.changed(
                        &f.at("math"),
                        "stickiness counts persons, so this is now `dau`",
                    );
                }
                node.insert("math".into(), "dau".into());
            }
        }
        _ => {
            if f.peek("math").is_some_and(|m| m == "total") {
                f.take("math");
            }
        }
    }
}

fn breakdown(f: &mut Fields, kind: Kind, notes: &mut Notes) -> Map<String, Value> {
    let mut result = Map::new();
    let mut breakdown_type = f.take("breakdown_type");
    let mut value = f
        .take("breakdown")
        .map(|v| unpack_noted(v, &f.at("breakdown"), notes));
    if breakdown_type.as_ref().is_some_and(|t| t == "undefined") {
        notes.changed(
            &f.at("breakdown_type"),
            "`undefined` means that there is none",
        );
        breakdown_type = None;
        // The interface wrote `false` or nothing here when there was no breakdown.
        value = value.filter(Value::is_string);
    }
    if breakdown_type.as_ref().is_some_and(|t| t == "events") {
        notes.changed(&f.at("breakdown_type"), "`events` is now `event`");
        breakdown_type = Some("event".into());
    }
    if value == Some(Value::Bool(false)) {
        value = None;
        notes.changed(&f.at("breakdown"), "`false` means that there is none");
    }
    if let Some(Value::Array(items)) = &mut value {
        let count = items.len();
        items.retain(|v| !v.is_null());
        if items.len() < count {
            notes.changed(&f.at("breakdown"), "empty entries left out");
        }
    }
    if breakdown_type.as_ref().is_some_and(|t| t == "cohort") {
        value = value.map(|v| cohort_ids(v, &f.at("breakdown"), notes));
    }

    let default_type = breakdown_type.clone().unwrap_or_else(|| "event".into());
    let several = breakdowns(f, &default_type, notes);
    if !several.is_empty() && kind == Kind::Trends {
        let mut several = several;
        if several.len() > 3 {
            notes.lossy(
                &f.at("breakdowns"),
                "only the first three breakdowns are possible",
            );
            several.truncate(3);
        }
        result.insert("breakdowns".into(), several.into());
    } else if !several.is_empty() {
        if value.is_some() {
            notes.changed(&f.at("breakdown"), "replaced by `breakdowns`");
        }
        let first = &several[0];
        if several.len() > 1 {
            let path = f.at("breakdowns");
            // `_breakdown_filter` refuses it. Our funnels can do as many as trends.
            match kind {
                Kind::Funnels if several.len() <= 3 => {
                    notes.changed(&path, "PostHog shows no funnel with several breakdowns");
                }
                _ => notes.block(&path, "only one breakdown is possible"),
            }
            result.insert("breakdowns".into(), several.into());
            return result;
        }
        if first.get("histogram_bin_count").is_some() {
            let path = format!("{}[0].histogram_bin_count", f.at("breakdowns"));
            notes.changed(&path, "left out, it has no effect here");
        }
        if let Some(index) = first.get("group_type_index") {
            result.insert("breakdown_group_type_index".into(), index.clone());
        }
        if first.get("normalize_url").is_some_and(|n| n == true) {
            result.insert("breakdown_normalize_url".into(), true.into());
        }
        breakdown_type = Some(first["type"].clone());
        value = Some(first["property"].clone());
    }
    if value.is_some() && breakdown_type.is_none() {
        breakdown_type = Some("event".into());
    }
    put(&mut result, "breakdown_type", breakdown_type);
    put(&mut result, "breakdown", value);
    for (key, only_trends) in [
        ("breakdown_normalize_url", false),
        ("breakdown_hide_other_aggregation", true),
    ] {
        let value = f.bool(notes, key);
        if !only_trends || kind == Kind::Trends {
            put(&mut result, key, value);
        } else if value == Some(true) {
            notes.changed(&f.at(key), "left out, it has no effect here");
        }
    }
    put(
        &mut result,
        "breakdown_limit",
        f.int(notes, "breakdown_limit"),
    );
    let index = f.int(notes, "breakdown_group_type_index");
    if !result.contains_key("breakdown_group_type_index") {
        put(&mut result, "breakdown_group_type_index", index);
    }
    if kind == Kind::Trends {
        let bins = f.int(notes, "breakdown_histogram_bin_count");
        put(&mut result, "breakdown_histogram_bin_count", bins);
    }
    result
}

fn cohort_ids(value: Value, path: &str, notes: &mut Notes) -> Value {
    let mut changed = false;
    let mut id = |v: Value| match (&v, to_int(&v)) {
        (Value::String(_), Some(id)) => {
            changed = true;
            id.into()
        }
        _ => v,
    };
    let result = match value {
        Value::Array(items) => items.into_iter().map(&mut id).collect(),
        other => id(other),
    };
    if changed {
        notes.changed(path, "cohort ids, now numbers");
    }
    result
}

fn breakdowns(f: &mut Fields, default_type: &Value, notes: &mut Notes) -> Vec<Value> {
    let path = f.at("breakdowns");
    let mut result = Vec::new();
    for (i, item) in f
        .list(notes, "breakdowns")
        .unwrap_or_default()
        .into_iter()
        .enumerate()
    {
        let path = format!("{path}[{i}]");
        let Value::Object(map) = item else {
            notes.lossy(&path, "not a breakdown, left out");
            continue;
        };
        let mut b = Fields::new(map, &path);
        // `value` was renamed to `property` in 1a3a550cf5.
        let property = b.take("property").or_else(|| {
            let old = b.take("value")?;
            notes.changed(&b.at("value"), "now called `property`");
            Some(old)
        });
        let Some(property) = property else {
            notes.lossy(&path, "a breakdown without a property, left out");
            continue;
        };
        let mut entry = Map::new();
        entry.insert("property".into(), property);
        let kind = b.take("type").unwrap_or_else(|| default_type.clone());
        entry.insert(
            "type".into(),
            if kind == "events" {
                "event".into()
            } else {
                kind
            },
        );
        put(&mut entry, "normalize_url", b.bool(notes, "normalize_url"));
        put(
            &mut entry,
            "histogram_bin_count",
            b.int(notes, "histogram_bin_count"),
        );
        put(
            &mut entry,
            "group_type_index",
            b.int(notes, "group_type_index"),
        );
        b.finish(notes, &[]);
        result.push(entry.into());
    }
    result
}

fn is_hidden(value: &Value, path: &str, notes: &mut Notes) -> bool {
    if !is_blank(value) && !value.is_boolean() {
        notes.lossy(path, "neither true nor false, so the series is shown");
    }
    *value == true
}

/// `hidden_legend_keys` of trends and stickiness: `{"1": true}` hides the second series.
fn hidden_indexes(f: &mut Fields, notes: &mut Notes) -> Option<Vec<i64>> {
    let path = f.at("hidden_legend_keys");
    let Value::Object(keys) = unpack_noted(f.take("hidden_legend_keys")?, &path, notes) else {
        notes.lossy(&path, "not an object, left out");
        return None;
    };
    let mut indexes = Vec::new();
    for (key, hidden) in keys {
        match key.parse::<u32>() {
            _ if !is_hidden(&hidden, &path, notes) => {}
            Ok(index) => indexes.push(i64::from(index)),
            Err(_) => notes.lossy(&path, "a hidden series that cannot be found is shown again"),
        }
    }
    indexes.sort_unstable();
    (!indexes.is_empty()).then_some(indexes)
}

/// `hidden_legend_keys` of funnels: `{"Chrome": true}`, before that
/// `{"events/$pageview/0/Chrome": true}`.
fn hidden_breakdowns(f: &mut Fields, notes: &mut Notes) -> Option<Vec<String>> {
    let path = f.at("hidden_legend_keys");
    let Value::Object(keys) = unpack_noted(f.take("hidden_legend_keys")?, &path, notes) else {
        notes.lossy(&path, "not an object, left out");
        return None;
    };
    let mut names = Vec::new();
    for (key, hidden) in keys {
        if !is_hidden(&hidden, &path, notes) {
            continue;
        }
        let parts: Vec<_> = key.splitn(4, '/').collect();
        let name = match parts[..] {
            [_, _, step, name] if step.parse::<u32>().is_ok() => name.to_owned(),
            _ => key,
        };
        if name.bytes().all(|b| b.is_ascii_digit()) {
            notes.lossy(&path, "a hidden series that cannot be found is shown again");
        } else if !names.contains(&name) {
            names.push(name);
        }
    }
    (!names.is_empty()).then_some(names)
}

fn trends(f: &mut Fields, notes: &mut Notes) -> Map<String, Value> {
    let mut t = Map::new();
    put(
        &mut t,
        "smoothingIntervals",
        f.int(notes, "smoothing_intervals"),
    );
    put(&mut t, "showLegend", f.bool(notes, "show_legend"));
    put(
        &mut t,
        "showAlertThresholdLines",
        f.bool(notes, "show_alert_threshold_lines"),
    );
    put(&mut t, "hiddenLegendIndexes", hidden_indexes(f, notes));
    let formats = enum_values("AggregationAxisFormat");
    put(
        &mut t,
        "aggregationAxisFormat",
        f.word(notes, "aggregation_axis_format", &formats),
    );
    put(
        &mut t,
        "aggregationAxisPrefix",
        f.text(notes, "aggregation_axis_prefix"),
    );
    put(
        &mut t,
        "aggregationAxisPostfix",
        f.text(notes, "aggregation_axis_postfix"),
    );
    put(&mut t, "decimalPlaces", f.number(notes, "decimal_places"));
    put(
        &mut t,
        "minDecimalPlaces",
        f.number(notes, "min_decimal_places"),
    );
    put(&mut t, "xAxisLabel", f.text(notes, "x_axis_label"));
    put(&mut t, "yAxisLabel", f.text(notes, "y_axis_label"));
    put(&mut t, "formula", f.text(notes, "formula"));
    put(
        &mut t,
        "display",
        f.word(notes, "display", &enum_values("ChartDisplayType")),
    );
    put(
        &mut t,
        "showValuesOnSeries",
        f.bool(notes, "show_values_on_series"),
    );
    put(
        &mut t,
        "showPercentStackView",
        f.bool(notes, "show_percent_stack_view"),
    );
    // The interface wrote `labels`, the converter read `label`.
    let labels = f.bool(notes, "show_labels_on_series");
    let label = f.bool(notes, "show_label_on_series");
    put(&mut t, "showLabelsOnSeries", labels.or(label));
    put(
        &mut t,
        "yAxisScaleType",
        f.word(notes, "y_axis_scale_type", &["log10", "linear"]),
    );
    put(
        &mut t,
        "showMultipleYAxes",
        f.bool(notes, "show_multiple_y_axes"),
    );
    t
}

fn stickiness(f: &mut Fields, notes: &mut Notes) -> Map<String, Value> {
    let mut s = Map::new();
    put(
        &mut s,
        "display",
        f.word(notes, "display", &enum_values("ChartDisplayType")),
    );
    put(&mut s, "showLegend", f.bool(notes, "show_legend"));
    put(&mut s, "hiddenLegendIndexes", hidden_indexes(f, notes));
    put(
        &mut s,
        "showValuesOnSeries",
        f.bool(notes, "show_values_on_series"),
    );
    put(
        &mut s,
        "showMultipleYAxes",
        f.bool(notes, "show_multiple_y_axes"),
    );
    let modes = enum_values("StickinessComputationMode");
    put(&mut s, "computedAs", f.word(notes, "computed_as", &modes));
    s
}

fn lifecycle(f: &mut Fields, notes: &mut Notes) -> Map<String, Value> {
    let mut l = Map::new();
    put(&mut l, "showLegend", f.bool(notes, "show_legend"));
    put(
        &mut l,
        "showValuesOnSeries",
        f.bool(notes, "show_values_on_series"),
    );
    if let Some(mut toggled) = f.text_list(notes, "toggledLifecycles") {
        let count = toggled.len();
        toggled.retain(|t| enum_values("LifecycleToggle").contains(&t.as_str()));
        if toggled.len() < count {
            notes.lossy(&f.at("toggledLifecycles"), "unknown entries left out");
        }
        l.insert("toggledLifecycles".into(), toggled.into());
    }
    l
}

fn funnels(f: &mut Fields, notes: &mut Notes) -> Map<String, Value> {
    let mut r = Map::new();
    let display = f.take("display");
    let mut viz = f.word(notes, "funnel_viz_type", &enum_values("FunnelVizType"));
    if viz.is_none() && display.as_ref().is_some_and(|d| d == "ActionsLineGraph") {
        // `FunnelTypeMixin.funnel_viz_type`: how trends were stored at first.
        viz = Some("trends".into());
        notes.changed(
            &f.at("display"),
            "a funnel shown as a line is a funnel trend",
        );
    } else if display.is_some_and(|d| d != "FunnelViz") {
        notes.changed(&f.at("display"), "left out, `funnel_viz_type` decides");
    }
    put(&mut r, "funnelVizType", viz);
    put(
        &mut r,
        "funnelOrderType",
        f.word(notes, "funnel_order_type", &enum_values("StepOrderValue")),
    );
    put(&mut r, "funnelFromStep", f.int(notes, "funnel_from_step"));
    put(&mut r, "funnelToStep", f.int(notes, "funnel_to_step"));

    // 0 means not set (`FunnelWindowMixin`).
    let window = f.positive(notes, "funnel_window_interval");
    let units = enum_values("FunnelConversionWindowTimeUnit");
    let unit = f.word(notes, "funnel_window_interval_unit", &units);
    let days = f.positive(notes, "funnel_window_days");
    match (window, days) {
        (None, Some(days)) => {
            // `FunnelWindowDaysMixin`. PostHog's converter lost this.
            r.insert("funnelWindowInterval".into(), days.into());
            r.insert("funnelWindowIntervalUnit".into(), "day".into());
            notes.changed(&f.at("funnel_window_days"), "now a window with a unit");
            if unit.is_some_and(|u| u != "day") {
                let path = f.at("funnel_window_interval_unit");
                notes.changed(&path, "left out, `funnel_window_days` is in days");
            }
        }
        (window, days) => {
            if days.is_some() {
                notes.changed(
                    &f.at("funnel_window_days"),
                    "left out, `funnel_window_interval` decides",
                );
            }
            put(&mut r, "funnelWindowInterval", window);
            put(&mut r, "funnelWindowIntervalUnit", unit);
        }
    }

    let references = enum_values("FunnelStepReference");
    put(
        &mut r,
        "funnelStepReference",
        f.word(notes, "funnel_step_reference", &references),
    );
    let types = enum_values("BreakdownAttributionType");
    let attribution = f.word(notes, "breakdown_attribution_type", &types);
    put(&mut r, "breakdownAttributionType", attribution);
    put(
        &mut r,
        "breakdownAttributionValue",
        f.int(notes, "breakdown_attribution_value"),
    );
    if f.peek("bin_count").is_some_and(|b| b == "auto") {
        f.take("bin_count");
        notes.changed(&f.at("bin_count"), "`auto` is what a missing value means");
    }
    put(&mut r, "binCount", f.positive(notes, "bin_count"));
    put(
        &mut r,
        "layout",
        f.word(notes, "layout", &enum_values("FunnelLayout")),
    );
    put(
        &mut r,
        "hiddenLegendBreakdowns",
        hidden_breakdowns(f, notes),
    );
    put(
        &mut r,
        "funnelAggregateByHogQL",
        f.text(notes, "funnel_aggregate_by_hogql"),
    );

    let path = f.at("exclusions");
    let mut exclusions = Vec::new();
    for (i, item) in f
        .list(notes, "exclusions")
        .unwrap_or_default()
        .into_iter()
        .enumerate()
    {
        let path = format!("{path}[{i}]");
        if is_blank(&item) {
            continue;
        }
        let Value::Object(map) = item else {
            notes.block(&path, "not an event or action");
            continue;
        };
        let kind = if map.get("type").is_some_and(|t| t == "actions") {
            "actions"
        } else {
            "events"
        };
        let mut e = Fields::new(map, &path);
        let steps = (
            e.int(notes, "funnel_from_step"),
            e.int(notes, "funnel_to_step"),
        );
        if let Some(mut node) = series_node(&mut e, kind, Kind::Lifecycle, notes) {
            // The check of the finished query says so if a step is missing.
            if let Value::Object(node) = &mut node {
                put(node, "funnelFromStep", steps.0);
                put(node, "funnelToStep", steps.1);
            }
            exclusions.push(node);
        }
        e.finish(notes, ENTITY_NO_EFFECT);
    }
    put(
        &mut r,
        "exclusions",
        (!exclusions.is_empty()).then_some(exclusions),
    );
    r
}

fn retention(f: &mut Fields, notes: &mut Notes) -> Map<String, Value> {
    let mut r = Map::new();
    put(
        &mut r,
        "retentionType",
        f.word(notes, "retention_type", &enum_values("RetentionType")),
    );
    put(
        &mut r,
        "retentionReference",
        f.word(notes, "retention_reference", &["total", "previous"]),
    );
    put(&mut r, "totalIntervals", f.int(notes, "total_intervals"));
    // One letter: migration 0109.
    let letter = match f.peek("period").and_then(Value::as_str) {
        Some("h") => Some("Hour"),
        Some("d") => Some("Day"),
        Some("w") => Some("Week"),
        Some("m") => Some("Month"),
        _ => None,
    };
    if letter.is_some() {
        f.take("period");
        notes.changed(&f.at("period"), "one letter, now the whole word");
    }
    let period = f.word(notes, "period", &enum_values("RetentionPeriod"));
    put(&mut r, "period", letter.map(str::to_owned).or(period));
    for (old, new) in [
        ("target_entity", "targetEntity"),
        ("returning_entity", "returningEntity"),
    ] {
        put(&mut r, new, retention_entity(f, old, notes));
    }
    let mode = f.word(
        notes,
        "mean_retention_calculation",
        &["simple", "weighted", "none"],
    );
    // Only `false` itself: `_insight_filter` reads the text "false" as true.
    let show = f.raw("show_mean").unwrap_or_default();
    if !show.is_null() && !show.is_boolean() {
        notes.changed(&f.at("show_mean"), "read as true, as in PostHog");
    }
    let default = if show == false { "none" } else { "simple" };
    r.insert(
        "meanRetentionCalculation".into(),
        mode.unwrap_or_else(|| default.into()).into(),
    );
    put(&mut r, "cumulative", f.bool(notes, "cumulative"));
    r
}

fn retention_entity(f: &mut Fields, key: &str, notes: &mut Notes) -> Option<Value> {
    let path = f.at(key);
    let raw = f.take(key)?;
    if is_variable(&raw) && !matches!(unpack(raw.clone()), Value::Object(_)) {
        notes.lossy(
            &path,
            "a template variable that was never filled in, left out",
        );
        return None;
    }
    let Value::Object(map) = unpack_noted(raw, &path, notes) else {
        notes.block(&path, "not an event or action");
        return None;
    };
    let mut e = Fields::new(map, &path);
    let mut entity = Map::new();
    if let Some(id) = e.take("id") {
        let is_action = e.peek("type").is_some_and(|t| t == "actions");
        let number = to_int(&id).filter(|_| is_action && id.is_string());
        if number.is_some() {
            notes.changed(&e.at("id"), "stored as another type, now a whole number");
        }
        entity.insert("id".into(), number.map_or(id, Value::from));
    }
    put(
        &mut entity,
        "type",
        e.word(notes, "type", &enum_values("EntityType")),
    );
    put(
        &mut entity,
        "kind",
        e.word(notes, "kind", &enum_values("RetentionEntityKind")),
    );
    put(&mut entity, "order", e.int(notes, "order"));
    for key in ["name", "custom_name", "uuid"] {
        put(&mut entity, key, e.text(notes, key));
    }
    if e.take("properties").is_some() {
        // `EntitiesDerivedMixin._parse_entity` read only the id and the type.
        notes.changed(
            &e.at("properties"),
            "left out, legacy retention never applied them",
        );
    }
    e.finish(notes, ENTITY_NO_EFFECT);
    (!entity.is_empty()).then(|| entity.into())
}

fn paths(f: &mut Fields, notes: &mut Notes) -> Map<String, Value> {
    let mut p = Map::new();
    put(
        &mut p,
        "pathsHogQLExpression",
        f.text(notes, "paths_hogql_expression"),
    );
    let mut types = f.text_list(notes, "include_event_types");
    if let Some(old) = f.text(notes, "path_type") {
        if types.is_none() {
            // `PathTypeMixin`: one type, before several were possible.
            notes.changed(&f.at("path_type"), "now a list");
            types = Some(vec![old]);
        } else {
            notes.changed(
                &f.at("path_type"),
                "left out, `include_event_types` decides",
            );
        }
    }
    put(&mut p, "includeEventTypes", types);
    if f.take("include_custom_events").is_some() {
        notes.lossy(
            &f.at("include_custom_events"),
            "paths cannot be limited to some custom events any more",
        );
    }
    put(&mut p, "startPoint", f.text(notes, "start_point"));
    put(&mut p, "endPoint", f.text(notes, "end_point"));
    put(
        &mut p,
        "pathGroupings",
        f.text_list(notes, "path_groupings"),
    );
    put(
        &mut p,
        "excludeEvents",
        f.text_list(notes, "exclude_events"),
    );
    put(&mut p, "stepLimit", f.int(notes, "step_limit"));
    put(
        &mut p,
        "pathReplacements",
        f.bool(notes, "path_replacements"),
    );
    put(
        &mut p,
        "localPathCleaningFilters",
        f.list(notes, "local_path_cleaning_filters"),
    );
    put(&mut p, "edgeLimit", f.int(notes, "edge_limit"));
    put(&mut p, "minEdgeWeight", f.int(notes, "min_edge_weight"));
    put(&mut p, "maxEdgeWeight", f.int(notes, "max_edge_weight"));
    p
}

fn funnel_paths(f: &mut Fields, notes: &mut Notes) -> Option<Value> {
    let kind = f.word(notes, "funnel_paths", &enum_values("FunnelPathType"))?;
    let path = f.at("funnel_filter");
    let Some(Value::Object(mut filter)) = f
        .take("funnel_filter")
        .map(|v| unpack_noted(v, &path, notes))
    else {
        notes.lossy(
            &f.at("funnel_paths"),
            "the funnel is missing, so these are paths of everyone",
        );
        return None;
    };
    let step = filter.remove("funnel_step").as_ref().and_then(to_int);
    filter.insert("insight".into(), "FUNNELS".into());
    let source = legacy(filter, &path, notes)?;
    let mut result = Map::new();
    result.insert("funnelPathType".into(), kind.into());
    result.insert("funnelSource".into(), source);
    put(&mut result, "funnelStep", step);
    Some(result.into())
}
