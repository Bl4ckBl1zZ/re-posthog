//! Experiments with their holdouts and shared metrics. What people see is in the flags,
//! which are copied before; results are counted again from the events.

use chrono::Duration;
use serde_json::{Value, json};

use super::legacy_metrics::{Metrics, converted, is_legacy, without_tests};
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
                      have, which cannot be converted without counting something else. They are \
                      kept but give no result: make them again";
const CONVERTED: &str = "have metrics of an older form, which PostHog calculates no more either. \
                         They were converted as PostHog does it. The numbers can differ from \
                         those it showed before, and are not comparable";
const AGAIN: &str =
    "Make the metrics again that have the note that they are of an older version of PostHog.";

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
    let has_metrics = !old.list("metrics").is_empty() || !old.list("metrics_secondary").is_empty();
    let (first, second) = if has_metrics {
        (
            Metrics::read(old.list("metrics"), &format!("{id}:primary")),
            Metrics::read(old.list("metrics_secondary"), &format!("{id}:secondary")),
        )
    } else {
        // Before there were metrics, the filters of an insight said what counts.
        let main = json!({"name": null, "filters": old.get("filters")});
        let others = old.list("secondary_metrics").iter();
        (
            Metrics::oldest([&main].into_iter(), &format!("{id}:primary")),
            Metrics::oldest(others, &format!("{id}:secondary")),
        )
    };
    if first.converted + second.converted > 0 {
        cx.notes.add(Warning, "metrics", CONVERTED, &id);
    }
    if first.stay + second.stay > 0 {
        cx.notes.add(Warning, "metrics", LEGACY, &id);
        cx.todo(old, old.any_text(&["name"]), "", AGAIN);
    }
    let mut criteria = object(old, "exposure_criteria");
    let both = old
        .list("metrics")
        .iter()
        .chain(old.list("metrics_secondary"));
    // One that stays in the old form shows no numbers, so it has no say.
    let counts: Vec<&Value> = both
        .filter(|metric| !is_legacy(metric) || converted(metric).is_some())
        .collect();
    if !counts.is_empty()
        && counts.iter().all(|metric| without_tests(metric))
        && let Some(criteria) = criteria.as_object_mut()
    {
        let entry = criteria.entry("filterTestAccounts");
        entry.or_insert(json!(true));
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
    if start.is_none() && old.moment("end_date").is_some() {
        let reason = "have an end but no start. The end was not copied, so they are drafts here";
        cx.notes.add(Warning, "end_date", reason, &id);
    }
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
        "exposure_criteria": criteria,
        "metrics": first.list,
        "metrics_secondary": second.list,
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
    let query = Metrics::read(
        std::slice::from_ref(old.get("query")),
        &format!("shared:{id}"),
    );
    if query.converted > 0 {
        cx.notes.add(Warning, "", CONVERTED, &id);
    }
    if query.stay > 0 {
        cx.notes.add(Warning, "", LEGACY, &id);
        cx.todo(old, old.any_text(&["name"]), "shared metric", AGAIN);
    }
    let query = query.list.into_iter().next().filter(Value::is_object);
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
        "query": query.unwrap_or_else(|| json!({})),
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
