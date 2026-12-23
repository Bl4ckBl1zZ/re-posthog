//! Settings and saved views of logs and traces. The rows have their own command.

use serde_json::{Value, json};

use super::row::Old;
use super::tables::{AUTHOR, Cx, Spec, TEAM, one, side};
use super::write::{PLAIN, Row, Target};
use crate::progress::Severity::Warning;

pub const SPECS: &[Spec] = &[
    Spec {
        source: "logs_logsview",
        sides: &[],
        make: |_, old| view(old, "logs"),
        target: Target {
            entity: "logs_views",
            table: "logs_views",
            refs: &[TEAM, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: "tracing_tracingview",
        sides: &[],
        make: |_, old| view(old, "tracing"),
        target: Target {
            entity: "tracing_views",
            table: "logs_views",
            refs: &[TEAM, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: "logs_logsexclusionrule",
        sides: &[],
        make: rule,
        target: Target {
            entity: "logs_sampling_rules",
            table: "logs_sampling_rules",
            refs: &[TEAM, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_team",
        sides: &[
            side("logs_teamlogsconfig", "team_id", "id"),
            side("tracing_teamtracingconfig", "team_id", "id"),
        ],
        make: settings,
        target: Target {
            entity: "logs_settings",
            table: "logs_settings",
            key: &["team_id"],
            refs: &[TEAM],
            ..PLAIN
        },
    },
];

fn view(old: &Old, product: &str) -> Vec<Row> {
    let filters = Some(old.get("filters")).filter(|filters| filters.is_object());
    let columns = Some(old.get("columns")).filter(|columns| columns.is_array());
    one(json!({
        "id": old.get("id"),
        "team_id": old.get("team_id"),
        "product": product,
        "short_id": old.get("short_id"),
        "name": old.any_text(&["name"]),
        "filters": filters.cloned().unwrap_or_else(|| json!({})),
        "columns": columns,
        "pinned": old.is("pinned"),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}

/// How long logs are kept is in the settings of the team.
fn settings(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let logs = cx.side("logs_teamlogsconfig", "team_id", old).first();
    let traces = cx.side("tracing_teamtracingconfig", "team_id", old).first();
    // The new instance looks at the usual names anyway.
    let keys = |kind: &str, usual: &str| {
        let mut keys: Vec<&str> = Vec::new();
        for (row, product) in [(logs, "logs"), (traces, "tracing")] {
            let list = row.map(|row| row.list(&format!("{product}_{kind}_attribute_keys")));
            for key in list.into_iter().flatten().filter_map(Value::as_str) {
                if key != usual && !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
        keys
    };
    let persons = keys("distinct_id", "posthogDistinctId");
    let sessions = keys("session_id", "sessionId");
    let days = traces.and_then(|row| row.number("retention_days"));
    let days = days.filter(|days| *days > 0).map(|days| days.min(3650));
    if persons.is_empty() && sessions.is_empty() && days.is_none() {
        return Vec::new();
    }
    one(json!({
        "team_id": old.get("id"),
        "traces_retention_days": days,
        "distinct_id_attribute_keys": persons,
        "session_id_attribute_keys": sessions,
    }))
}

fn rule(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let kind = old.any_text(&["rule_type"]);
    if !["severity_sampling", "path_drop", "rate_limit"].contains(&kind) {
        let reason = "are of a kind that the new instance does not know. They were not copied";
        cx.notes.add(Warning, "", reason, old.id("id"));
        return Vec::new();
    }
    let config = Some(old.get("config")).filter(|config| config.is_object());
    let filters = Some(old.get("scope_attribute_filters")).filter(|list| list.is_array());
    one(json!({
        "id": old.get("id"),
        "team_id": old.get("team_id"),
        "name": old.any_text(&["name"]),
        "enabled": old.is("enabled"),
        "priority": old.number("priority").unwrap_or(0),
        "rule_type": kind,
        "scope_service": old.text("scope_service"),
        "scope_path_pattern": old.text("scope_path_pattern"),
        "scope_attribute_filters": filters.cloned().unwrap_or_else(|| json!([])),
        "config": config.cloned().unwrap_or_else(|| json!({})),
        "source": if old.any_text(&["source"]) == "spans" { "spans" } else { "logs" },
        "version": old.number("version").unwrap_or(1),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}
