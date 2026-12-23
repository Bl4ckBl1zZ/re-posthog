//! Error tracking: issues, the fingerprints that belong to them, rules and releases.
//! Source maps have files and are in [`super::symbols`].

use serde_json::{Value, json};

use super::row::Old;
use super::tables::{Cx, Side, Spec, TEAM, given, one, side};
use super::write::{Need, PLAIN, Ref, Row, Target};
use crate::progress::Severity::{Info, Warning};

const FINGERPRINTS: &str = "posthog_errortrackingissuefingerprintv2";
const ASSIGNED: &str = "posthog_errortrackingissueassignment";

const ASSIGNEE: Ref = Ref {
    column: "assignee_id",
    table: "users",
    to: ("id", "bigint"),
    need: Need::Never,
};

const fn rules(source: &'static str, entity: &'static str, make: Make) -> Spec {
    const NONE: &[Side] = &[];
    Spec {
        source,
        sides: NONE,
        make,
        target: Target {
            entity,
            table: "error_rules",
            refs: &[TEAM, ASSIGNEE],
            ..PLAIN
        },
    }
}

type Make = fn(&mut Cx<'_>, &Old) -> Vec<Row>;

pub const SPECS: &[Spec] = &[
    Spec {
        source: "posthog_errortrackingissue",
        sides: &[
            side(FINGERPRINTS, "issue_id", "id"),
            side(ASSIGNED, "issue_id", "id"),
        ],
        make: issue,
        target: Target {
            entity: "error_issues",
            table: "error_issues",
            refs: &[TEAM, ASSIGNEE],
            ..PLAIN
        },
    },
    Spec {
        source: FINGERPRINTS,
        sides: &[],
        make: fingerprint,
        target: Target {
            entity: "error_fingerprints",
            table: "error_fingerprints",
            key: &["team_id", "fingerprint"],
            refs: &[
                TEAM,
                Ref {
                    column: "issue_id",
                    table: "error_issues",
                    to: ("id", "uuid"),
                    need: Need::Always,
                },
            ],
            ..PLAIN
        },
    },
    rules(
        "posthog_errortrackinggroupingrule",
        "error_grouping_rules",
        grouping,
    ),
    rules(
        "posthog_errortrackingsuppressionrule",
        "error_suppression_rules",
        suppression,
    ),
    rules(
        "posthog_errortrackingassignmentrule",
        "error_assignment_rules",
        assignment,
    ),
    Spec {
        source: "posthog_errortrackingrelease",
        sides: &[],
        make: release,
        target: Target {
            entity: "error_releases",
            table: "error_releases",
            refs: &[TEAM],
            ..PLAIN
        },
    },
];

const ROLE: &str = "are assigned to a role or a group, which the new instance does not have. They \
                    have no assignee now";

fn issue(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let id = old.id("id");
    let status = match old.text("status").unwrap_or("active") {
        status @ ("active" | "suppressed" | "resolved") => status,
        // Suppressed would drop new events.
        "pending_release" | "archived" => "resolved",
        _ => {
            let reason = "have a status that the new instance does not know. They are open now";
            cx.notes.add(Warning, "status", reason, &id);
            "active"
        }
    };
    let assigned = cx.side(ASSIGNED, "issue_id", old).first();
    let assignee = assigned.and_then(|link| link.number("user_id"));
    if assigned.is_some() && assignee.is_none() {
        cx.notes.add(Info, "assignee", ROLE, &id);
    }
    if old.text("severity").is_some() {
        let reason = "have a severity, which the new instance does not have";
        cx.notes.add(Info, "severity", reason, &id);
    }
    let seen = cx.side(FINGERPRINTS, "issue_id", old).iter();
    // Compared as times: the text can have fractions of a second or none.
    let seen = seen.filter_map(|print| print.moment("first_seen")).min();
    // Without a time the next event would open it again.
    let resolved = old.time(&["resolved_at", "state_updated_at", "created_at"]);
    one(json!({
        "id": id,
        "team_id": old.get("team_id"),
        "name": old.any_text(&["name"]),
        "description": old.any_text(&["description"]),
        "status": status,
        "assignee_id": assignee,
        "first_seen": seen.map_or_else(|| old.time(&["created_at"]), |seen| json!(seen)),
        "resolved_at": (status == "resolved").then_some(resolved),
        "created_at": old.time(&["created_at"]),
    }))
}

fn fingerprint(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    one(json!({
        "team_id": old.get("team_id"),
        "fingerprint": old.get("fingerprint"),
        "issue_id": old.get("issue_id"),
        // Merged or split: events of before name another issue.
        "is_moved": old.number("version").unwrap_or(0) > 0,
        "first_seen": old.time(&["first_seen", "created_at"]),
    }))
}

fn rule(cx: &mut Cx<'_>, old: &Old, kind: &str) -> Vec<Row> {
    let id = old.id("id");
    if given(old.get("disabled_data")).is_some() {
        let reason = "were switched off by PostHog because of an error. Not copied";
        cx.notes.add(Info, kind, reason, &id);
        return Vec::new();
    }
    if !app_errors::knows_filter(old.get("filters")) {
        let reason = "have a filter that the new instance cannot read. They do nothing until \
                      somebody corrects them";
        cx.notes.add(Warning, kind, reason, &id);
    }
    let rate = old.get("sampling_rate").as_f64().unwrap_or(1.0);
    one(json!({
        "id": id,
        "team_id": old.get("team_id"),
        "kind": kind,
        "filters": old.or("filters", json!({})),
        "description": old.any_text(&["description"]),
        "assignee_id": old.get("user_id"),
        "sampling_rate": rate.clamp(0.0, 1.0),
        "order_key": old.number("order_key").unwrap_or(0),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}

fn grouping(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let has = |name: &str| old.get(name) != &Value::Null;
    if !has("user_id") && (has("role_id") || has("user_group_id")) {
        cx.notes.add(Info, "grouping", ROLE, old.id("id"));
    }
    rule(cx, old, "grouping")
}

fn suppression(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    rule(cx, old, "suppression")
}

fn assignment(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.number("user_id").is_none() {
        let reason =
            "assign to a role or a group, which the new instance does not have. Not copied";
        cx.notes.add(Warning, "assignment", reason, old.id("id"));
        return Vec::new();
    }
    rule(cx, old, "assignment")
}

fn release(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    one(json!({
        "id": old.get("id"),
        "team_id": old.get("team_id"),
        "hash_id": old.get("hash_id"),
        "version": old.any_text(&["version"]),
        "project": old.any_text(&["project"]),
        "metadata": given(old.get("metadata")),
        "created_at": old.time(&["created_at"]),
    }))
}
