//! Alerts on logs. Here an alert is on an insight, so each gets one: a query that counts the
//! logs. PostHog tells once when an alert starts, so these do too. Their channels come with
//! those of the other alerts.

use app_logs::hogql::{Checks, bad_checks, count};
use serde_json::{Value, json};

use super::paused;
use super::row::{Old, sha256};
use super::tables::{AUTHOR, Cx, INSIGHT, Spec, TEAM, given, one};
use super::write::{Need, PLAIN, Ref, Row, Target};
use crate::progress::Severity::{Info, Warning};

const SOURCE: &str = "logs_logsalertconfiguration";

pub const SPECS: &[Spec] = &[
    Spec {
        source: SOURCE,
        sides: &[],
        make: insight,
        target: Target {
            entity: "logs_alert_insights",
            table: "insights",
            refs: &[TEAM, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: SOURCE,
        sides: &[],
        make: alert,
        target: Target {
            entity: "logs_alerts",
            table: "alerts",
            refs: &[
                TEAM,
                Ref {
                    need: Need::Always,
                    ..INSIGHT
                },
                AUTHOR,
            ],
            quiet: &[
                "state",
                "last_notified_at",
                "last_checked_at",
                "snoozed_until",
                "moved_note",
            ],
            ..PLAIN
        },
    },
    Spec {
        source: SOURCE,
        sides: &[],
        make: waiting,
        target: paused::target("paused_logs_alerts"),
    },
    // Newer versions can have alerts that are only there.
    Spec {
        source: "alerts_platformalertconfiguration",
        sides: &[],
        make: only_there,
        target: Target {
            entity: "platform_alerts",
            table: "alerts",
            ..PLAIN
        },
    },
];

/// The same at each copy. Below zero, where no insight of the source or of this instance is,
/// and exact in JavaScript.
fn insight_id(alert: &str) -> i64 {
    let hash = sha256(&format!("insight of the logs alert {alert}"));
    let number = hash
        .iter()
        .take(6)
        .fold(0, |sum, byte| sum << 8 | i64::from(*byte));
    -1 - number
}

fn short_id(alert: &str) -> String {
    const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let hash = sha256(&format!("short id of the logs alert {alert}"));
    let letters = hash.iter().take(12);
    letters
        .map(|byte| char::from(LETTERS[usize::from(*byte) % LETTERS.len()]))
        .collect()
}

struct Rule {
    is_above: bool,
    limit: i64,
    /// Fires if so many ...
    bad: u32,
    /// ... of the last so many checks were bad.
    of: u32,
    minutes: u32,
    every: u32,
}

impl Rule {
    fn of(old: &Old) -> Self {
        let number = |name: &str, usual: i64, most: i64| {
            let number = old.number(name).unwrap_or(usual).clamp(1, most);
            u32::try_from(number).unwrap_or(1)
        };
        let of = number("evaluation_periods", 1, 100);
        Self {
            is_above: old.text("threshold_operator") != Some("below"),
            limit: old.number("threshold_count").unwrap_or(100),
            bad: number("datapoints_to_alarm", 1, i64::from(of)),
            of,
            minutes: number("window_minutes", 5, 1440),
            every: number("check_interval_minutes", 5, 1440),
        }
    }

    /// None: our SQL cannot ask for one of the filters.
    fn query(&self, old: &Old) -> Option<String> {
        let filters = old.get("filters");
        let made = match self.of {
            1 => count(filters, self.minutes),
            of => bad_checks(
                filters,
                &Checks {
                    minutes: self.minutes,
                    every: self.every,
                    count: of,
                    is_above: self.is_above,
                    limit: self.limit,
                },
            ),
        };
        made.ok()
    }

    fn bounds(&self) -> Value {
        match (self.of, self.is_above) {
            (1, true) => json!({"lower": null, "upper": self.limit}),
            (1, false) => json!({"lower": self.limit, "upper": null}),
            _ => json!({"lower": null, "upper": self.bad - 1}),
        }
    }

    fn text(&self) -> String {
        let than = if self.is_above { "more" } else { "fewer" };
        let (limit, minutes) = (self.limit, self.minutes);
        match self.of {
            1 => "Made for an alert on logs.".into(),
            of => format!(
                "Made for an alert on logs. It counts how many of the last {of} checks, {} minutes \
                 apart, found {than} than {limit} logs in {minutes} minutes, and is 0 if the \
                 latest one did not.",
                self.every
            ),
        }
    }
}

fn insight(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let (id, rule) = (old.id("id"), Rule::of(old));
    let Some(query) = rule.query(old) else {
        let reason = "have a filter that the new instance does not know. They are not copied: \
                      make them again on the logs page";
        cx.notes.add(Warning, "", reason, &id);
        let todo = "Make this alert again: search on the logs page, then press \"Alert\". One of \
                    its filters does not exist here.";
        cx.todo(old, old.any_text(&["name"]), "", todo);
        return Vec::new();
    };
    one(json!({
        "id": insight_id(&id),
        "team_id": old.get("team_id"),
        "short_id": short_id(&id),
        "name": old.any_text(&["name"]),
        "description": rule.text(),
        "query": {"kind": "DataVisualizationNode", "source": {"kind": "HogQLQuery", "query": query}},
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}

/// Why an alert cannot start as it is.
fn problem(old: &Old) -> Option<(&'static str, &'static str)> {
    if old.text("owner") == Some("platform") {
        return Some((
            "were moved to another part of PostHog, and their settings here may be old. They stay \
             switched off: compare them, then switch them on",
            "Its settings may be old, since PostHog had moved it. Compare them with the old \
             instance, then switch it on.",
        ));
    }
    if old.text("state") == Some("broken") {
        return Some((
            "were given up by PostHog, since their checks failed. They stay switched off: look at \
             them, then switch them on",
            "PostHog had given it up, since its checks failed. Look at it, then switch it on.",
        ));
    }
    None
}

fn alert(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let (id, rule) = (old.id("id"), Rule::of(old));
    if rule.query(old).is_none() {
        return Vec::new();
    }
    let mut note = None;
    if old.is("enabled") {
        if let Some((reason, todo)) = problem(old) {
            cx.notes.add(Warning, "", reason, &id);
            cx.todo(old, old.any_text(&["name"]), "", todo);
            note = Some(todo);
        } else {
            cx.notes.add(Info, "", paused::NOTE, &id);
            note = Some(paused::REASON);
        }
    }
    let state = match old.text("state") {
        Some("firing" | "pending_resolve") => "Firing",
        Some("snoozed") => "Snoozed",
        _ => "Not firing",
    };
    let snoozed = Some(old.get("snooze_until")).filter(|_| state == "Snoozed");
    one(json!({
        "id": id,
        "team_id": old.get("team_id"),
        "insight_id": insight_id(&id),
        "name": old.any_text(&["name"]),
        "condition": {"type": "absolute_value"},
        "threshold": {
            "id": id,
            "created_at": old.time(&["created_at"]),
            "name": "",
            "configuration": {"type": "absolute", "bounds": rule.bounds()},
        },
        "config": {
            "type": "HogQLAlertConfig",
            "once": true,
            "cooldown_minutes": old.number("cooldown_minutes").unwrap_or(0).max(0),
        },
        "schedule_restriction": given(old.get("schedule_restriction")),
        "calculation_interval": match rule.every {
            0..15 => "real_time",
            15..60 => "every_15_minutes",
            _ => "hourly",
        },
        "enabled": false,
        "moved_note": note,
        "state": state,
        "snoozed_until": snoozed,
        "last_notified_at": old.get("last_notified_at"),
        "last_checked_at": old.get("last_checked_at"),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
    }))
}

fn waiting(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let starts = old.is("enabled") && problem(old).is_none();
    if !starts || Rule::of(old).query(old).is_none() {
        return Vec::new();
    }
    paused::row("alerts", &old.id("id"))
}

fn only_there(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.get("legacy_configuration_id").is_null() && old.is("enabled") {
        let reason = "are kept by a new part of PostHog that is not read. They are not copied: \
                      make them again";
        cx.notes.add(
            Warning,
            old.any_text(&["source_kind"]),
            reason,
            old.id("id"),
        );
        let todo = "Make this alert again. It is kept by a new part of PostHog that is not read.";
        cx.todo(old, old.any_text(&["name"]), "", todo);
    }
    Vec::new()
}
