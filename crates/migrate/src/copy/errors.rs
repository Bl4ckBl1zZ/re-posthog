//! Error tracking: issues, the fingerprints that belong to them, rules and releases.
//! Source maps have files and are in [`super::symbols`].

use serde_json::json;

use super::row::Old;
use super::tables::{Cx, Side, Spec, TEAM, given, is_blank, one, side};
use super::write::{Need, PLAIN, Ref, Row, Target, Todo};
use crate::progress::Severity::{Info, Warning};

const FINGERPRINTS: &str = "posthog_errortrackingissuefingerprintv2";
const ASSIGNED: &str = "posthog_errortrackingissueassignment";
const TAG_RULES: &str = "posthog_errortrackingissuetagrule";
const TAGS: &str = "posthog_errortrackingissuetag";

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
    rules(
        "posthog_errortrackingseverityrule",
        "error_severity_rules",
        severity_rule,
    ),
    rules(TAG_RULES, "error_tag_rules", tag_rule),
    Spec {
        source: TAGS,
        sides: &[
            side(TAG_RULES, "team_id", "team_id"),
            side(TAGS, "issue_id", "issue_id"),
        ],
        make: tag,
        target: Target {
            entity: "error_issue_tags",
            table: "error_issue_tags",
            key: &["issue_id", "name"],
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
    // Only added: a frame is always the same, and there can be very many.
    Spec {
        source: "posthog_errortrackingstackframe",
        sides: &[],
        make: frame,
        target: Target {
            entity: "error_frames",
            table: "error_frames",
            key: &["team_id", "raw_id"],
            refs: &[TEAM],
            track: false,
            ..PLAIN
        },
    },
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

const ROLE: &str = "were assigned to this role, or to a group, which the new instance does not \
                    have. They have no assignee now";
const ONE_MEMBER: &str = "were assigned to a role with one member, who is the assignee now";
const RULE: &str = "assigned issues to this role, or to a group, which the new instance does not \
                    have. Not copied";
const ASSIGN: &str =
    "The new instance has no roles. Assign the issues and rules of this role to a person.";

/// The person for a row of a role: its only member. Otherwise nobody, and the role is named.
fn person(cx: &mut Cx<'_>, row: &Old, item: &str, id: &str, lost: &'static str) -> Option<i64> {
    if let Some(user) = row.number("user_id") {
        return Some(user);
    }
    if is_blank(row.get("role_id")) && is_blank(row.get("user_group_id")) {
        return None;
    }
    let env = cx.env;
    let role = env.roles.get(&row.id("role_id"));
    if let Some([user]) = role.map(|role| role.members.as_slice()) {
        cx.notes.add(Info, item, ONE_MEMBER, id);
        return Some(*user);
    }
    let name = role.map_or("a group", |role| role.name.as_str());
    cx.notes.add(Warning, name, lost, id);
    if let Some(role) = role {
        cx.notes.todo(Todo {
            id: row.id("role_id"),
            team: None,
            name: role.name.clone(),
            detail: String::new(),
            todo: ASSIGN,
        });
    }
    None
}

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
    let assigned = assigned.map(|link| Old(link.0.clone()));
    let assignee = assigned.and_then(|link| person(cx, &link, "assignee", &id, ROLE));
    let severity = old.text("severity");
    let known = severity.filter(|name| SEVERITIES.contains(name));
    if severity.is_some() && known.is_none() {
        let reason = "have a severity that the new instance does not know. They have none now";
        cx.notes.add(Warning, "severity", reason, &id);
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
        "severity": known,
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

fn rule(cx: &mut Cx<'_>, old: &Old, kind: &str, assignee: Option<i64>) -> Vec<Row> {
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
        "assignee_id": assignee,
        "sampling_rate": rate.clamp(0.0, 1.0),
        "order_key": old.number("order_key").unwrap_or(0),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}

fn grouping(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let assignee = person(cx, old, "grouping", &old.id("id"), ROLE);
    rule(cx, old, "grouping", assignee)
}

fn suppression(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    rule(cx, old, "suppression", None)
}

fn assignment(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    match person(cx, old, "assignment", &old.id("id"), RULE) {
        Some(user) => rule(cx, old, "assignment", Some(user)),
        None => Vec::new(),
    }
}

/// The rule with one more column.
fn with(mut rows: Vec<Row>, column: &str, value: &str) -> Vec<Row> {
    for row in &mut rows {
        row.insert(column.to_owned(), json!(value));
    }
    rows
}

const SEVERITIES: [&str; 4] = ["low", "medium", "high", "critical"];

fn severity_rule(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let severity = old.any_text(&["severity"]);
    if !SEVERITIES.contains(&severity) {
        let reason = "set a severity that the new instance does not know. Not copied";
        cx.notes.add(Warning, "severity", reason, old.id("id"));
        return Vec::new();
    }
    with(rule(cx, old, "severity", None), "severity", severity)
}

/// The name of a tag here is the label of its rule. PostHog has a key as well.
fn label(rule: &Old) -> Option<String> {
    let label: String = rule.any_text(&["label"]).trim().chars().take(128).collect();
    (!label.is_empty()).then_some(label)
}

const ASKS_AI: &str = "Not copied: this rule for a tag asks an AI, which the new instance does not do. Make a \
                       rule with a filter if the tag is still needed.";

fn tag_rule(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    // An older version has no other kind than `property`.
    if !["", "property"].contains(&old.any_text(&["kind"])) {
        let reason = "give a tag by asking an AI, which the new instance does not do. Not copied";
        cx.notes.add(Warning, "tag", reason, old.id("id"));
        cx.todo(old, old.any_text(&["label"]), "", ASKS_AI);
        return Vec::new();
    }
    let Some(label) = label(old) else {
        return Vec::new();
    };
    with(rule(cx, old, "tag", None), "tag", &label)
}

/// A tag that an issue has, or that somebody took away by hand, so that no rule brings it back.
fn tag(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let rules = cx.side(TAG_RULES, "team_id", old);
    let name = |tag: &Old| {
        let key = tag.text("key")?;
        label(rules.iter().find(|rule| rule.text("key") == Some(key))?)
    };
    // Whether it is there. None: a rule has looked and found nothing.
    let is_there = |tag: &Old| match tag.get("value").as_bool() {
        Some(true) => Some(true),
        Some(false) if tag.text("source") == Some("manual") => Some(false),
        _ => None,
    };
    let (Some(mine), Some(there)) = (name(old), is_there(old)) else {
        return Vec::new();
    };
    // Two keys can have one label. Then it is one tag, and it counts that it is there.
    let is_other_first = cx.side(TAGS, "issue_id", old).iter().any(|other| {
        let rank = |tag: &Old, there: bool| (!there, tag.id("id"));
        name(other).as_ref() == Some(&mine)
            && is_there(other).is_some_and(|it| rank(other, it) < rank(old, there))
    });
    if is_other_first {
        return Vec::new();
    }
    one(json!({
        "issue_id": old.get("issue_id"),
        "name": mine,
        "team_id": old.get("team_id"),
        "is_removed": !there,
        "created_at": old.time(&["updated_at", "created_at"]),
    }))
}

/// The code around a frame. The page asks for it by the id that is in the event.
fn frame(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if !old.get("context").is_object() {
        return Vec::new();
    }
    let mut contents = old.get("contents").clone();
    if let Some(contents) = contents.as_object_mut() {
        contents.remove("junk_drawer");
        contents.remove("code_variables");
    }
    let id = contents["raw_id"].as_str().map(str::to_owned);
    let id = id.unwrap_or_else(|| {
        let part = old.number("part").unwrap_or(0);
        format!("{}/{part}", old.any_text(&["raw_id"]))
    });
    one(json!({
        "team_id": old.get("team_id"),
        "raw_id": id,
        "contents": contents,
        "context": old.get("context"),
        "seen_at": cx.env.now,
        // Nobody sees old ones again, so they would be cleaned up.
        "is_copied": true,
    }))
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
