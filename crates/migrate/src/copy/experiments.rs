//! Experiments with their holdouts and shared metrics. What people see is in the flags,
//! which are copied before; results are counted again from the events.

use chrono::Duration;
use serde_json::{Value, json};

use super::row::Old;
use super::tables::{AUTHOR, Cx, Spec, TEAM, given, one, side};
use super::write::{Need, PLAIN, Ref, Row, Target};
use crate::progress::Severity::Warning;

const TAGS: &str = "posthog_taggeditem";
const SHARED: &str = "posthog_experimentsavedmetric";

const fn of(column: &'static str, table: &'static str, need: Need) -> Ref {
    Ref {
        column,
        table,
        to: ("id", "bigint"),
        need,
    }
}

pub const SPECS: &[Spec] = &[
    Spec {
        source: "posthog_experimentholdout",
        sides: &[],
        make: holdout,
        target: Target {
            entity: "experiment_holdouts",
            table: "experiment_holdouts",
            refs: &[TEAM, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_experiment",
        sides: &[
            side(TAGS, "experiment_id", "id"),
            side(TAGS, "object_id", "id"),
        ],
        make: experiment,
        target: Target {
            entity: "experiments",
            table: "experiments",
            refs: &[
                TEAM,
                of("feature_flag_id", "feature_flags", Need::Always),
                of("holdout_id", "experiment_holdouts", Need::Never),
                AUTHOR,
            ],
            ..PLAIN
        },
    },
    Spec {
        source: SHARED,
        sides: &[
            side(SHARED, "team_id", "team_id"),
            side(TAGS, "experiment_saved_metric_id", "id"),
            side(TAGS, "object_id", "id"),
        ],
        make: shared,
        target: Target {
            entity: "experiment_saved_metrics",
            table: "experiment_saved_metrics",
            refs: &[TEAM, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_experimenttosavedmetric",
        sides: &[side("posthog_experiment", "id", "experiment_id")],
        make: link,
        target: Target {
            entity: "experiment_saved_metric_links",
            table: "experiment_saved_metric_links",
            refs: &[
                TEAM,
                of("experiment_id", "experiments", Need::Always),
                of("saved_metric_id", "experiment_saved_metrics", Need::Always),
            ],
            ..PLAIN
        },
    },
];

const LEGACY: &str = "have metrics of an older form, or of a kind that the new instance does not \
                      have. They are kept but give no result: make them again";

fn object(old: &Old, name: &str) -> Value {
    let value = old.get(name);
    if value.is_object() {
        value.clone()
    } else {
        json!({})
    }
}

fn list(old: &Old, name: &str) -> Value {
    json!(old.list(name))
}

fn holdout(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    one(json!({
        "id": old.get("id"),
        "team_id": old.get("team_id"),
        "name": old.any_text(&["name"]),
        "description": old.text("description"),
        "filters": list(old, "filters"),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}

fn experiment(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.is("deleted") {
        return Vec::new();
    }
    let id = old.id("id");
    let metrics = old
        .list("metrics")
        .iter()
        .chain(old.list("metrics_secondary"));
    // Before there were metrics, the filters of an insight said what counts.
    let filters = old.get("filters");
    let is_oldest = ["events", "actions"].iter().any(|name| {
        let list = filters[*name].as_array();
        list.is_some_and(|list| !list.is_empty())
    });
    let is_oldest = is_oldest || !old.list("secondary_metrics").is_empty();
    if metrics
        .clone()
        .any(|metric| !app_experiments::knows_metric(metric))
        || is_oldest && metrics.count() == 0
    {
        cx.notes.add(Warning, "metrics", LEGACY, &id);
    }
    if given(old.get("exposure_cohort_id")).is_some() {
        let reason = "count only members of a cohort, which the new instance does not. Compare \
                      their results";
        cx.notes.add(Warning, "exposure_cohort", reason, &id);
    }
    if given(old.get("feature_flag_rule_id")).is_some() {
        let reason = "belong to one rule of a flag. The new instance counts everybody who got a \
                      variant of the flag";
        cx.notes.add(Warning, "feature_flag_rule", reason, &id);
    }
    // An end needs a start before it.
    let start = old.moment("start_date");
    let end = old.moment("end_date").filter(|_| start.is_some());
    let end = end.map(|end| start.map_or(end, |start| end.max(start + Duration::milliseconds(1))));
    let conclusion = old
        .text("conclusion")
        .filter(|name| ["won", "lost", "inconclusive", "stopped_early", "invalid"].contains(name));
    // Its former place.
    let parameters = object(old, "parameters");
    let excluded = old.get("excluded_variants").as_array();
    let excluded = excluded.or_else(|| parameters["excluded_variants"].as_array());
    let excluded = excluded.into_iter().flatten().filter(|key| key.is_string());
    let excluded: Vec<&Value> = excluded.collect();
    let web = old.text("type") == Some("web");
    one(json!({
        "id": old.get("id"),
        "team_id": old.get("team_id"),
        "feature_flag_id": old.get("feature_flag_id"),
        "holdout_id": old.get("holdout_id"),
        "name": old.any_text(&["name"]),
        "description": old.text("description"),
        "type": if web { "web" } else { "product" },
        "variants": given(old.get("variants")),
        "parameters": parameters,
        "running_time_calculation": object(old, "running_time_calculation"),
        "excluded_variants": excluded,
        "exposure_criteria": object(old, "exposure_criteria"),
        "metrics": list(old, "metrics"),
        "metrics_secondary": list(old, "metrics_secondary"),
        "primary_metrics_ordered_uuids": given(old.get("primary_metrics_ordered_uuids")),
        "secondary_metrics_ordered_uuids": given(old.get("secondary_metrics_ordered_uuids")),
        "stats_config": object(old, "stats_config"),
        "scheduling_config": object(old, "scheduling_config"),
        "only_count_matured_users": old.is("only_count_matured_users"),
        "start_date": start,
        "end_date": end,
        "conclusion": conclusion,
        "conclusion_comment": old.text("conclusion_comment"),
        "archived": old.is("archived"),
        "flag_archived_too": old.is("feature_flag_auto_archived"),
        "tags": cx.tags(old, "experiment_id", "object_id", "experiment"),
        "version": old.number("version").unwrap_or(0),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}

fn shared(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let id = old.id("id");
    if !app_experiments::knows_metric(old.get("query")) {
        cx.notes.add(Warning, "", LEGACY, &id);
    }
    // Names are unique here, also in lower case. The oldest one keeps it.
    let mut name = old.any_text(&["name"]).to_owned();
    let mut same = cx.side(SHARED, "team_id", old).iter();
    let is_later = same.any(|other| {
        other.number("id") < old.number("id")
            && other.any_text(&["name"]).to_lowercase() == name.to_lowercase()
    });
    if is_later {
        name = format!("{name} ({id})");
    }
    one(json!({
        "id": old.get("id"),
        "team_id": old.get("team_id"),
        "name": name,
        "description": old.text("description"),
        "query": old.or("query", json!({})),
        "tags": cx.tags(old, "experiment_saved_metric_id", "object_id", "experimentsavedmetric"),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}

fn link(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let experiment = cx.side("posthog_experiment", "id", old).first();
    let team = experiment.map(|experiment| experiment.get("team_id").clone());
    one(json!({
        "id": old.get("id"),
        "team_id": team,
        "experiment_id": old.get("experiment_id"),
        "saved_metric_id": old.get("saved_metric_id"),
        "metadata": object(old, "metadata"),
        "created_at": old.time(&["created_at"]),
    }))
}
