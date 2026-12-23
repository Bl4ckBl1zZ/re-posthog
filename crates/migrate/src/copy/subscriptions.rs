//! Reports of insights and dashboards. They wait for the cutover.

use app_alerts::{FREQUENCIES, WEEKDAYS};
use serde_json::{Value, json};

use super::paused;
use super::row::Old;
use super::tables::{AUTHOR, Cx, DASHBOARD, ERASED, INSIGHT, Spec, TEAM, one, side};
use super::write::{PLAIN, Row, Target};
use crate::progress::Severity::{Info, Warning};

const CHOSEN: &str = "posthog_subscription_dashboard_export_insights";

pub const SPECS: &[Spec] = &[
    Spec {
        source: "posthog_subscription",
        sides: &[side(CHOSEN, "subscription_id", "id")],
        make: subscription,
        target: Target {
            entity: "subscriptions",
            table: "subscriptions",
            refs: &[TEAM, INSIGHT, DASHBOARD, AUTHOR],
            quiet: &["next_delivery_date", "moved_note"],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_subscription",
        sides: &[],
        make: waiting,
        target: paused::target("paused_subscriptions"),
    },
];

/// Off unless the column says otherwise; older versions have no such column.
fn is_on(old: &Old) -> bool {
    !old.is("deleted") && old.get("enabled").as_bool() != Some(false)
}

fn is_slack(old: &Old) -> bool {
    old.text("target_type") == Some("slack")
}

const SLACK: &str =
    "Enter the address of an incoming webhook for its channel in Slack, then switch it on.";
const AGAIN: &str = "Not copied, since the new instance does not have reports of this kind. Make another one for an \
                     insight or a dashboard.";

/// Why it cannot be here.
fn unfit(old: &Old) -> Option<&'static str> {
    let has = |name: &str| old.number(name).is_some();
    if has("insight_id") == has("dashboard_id") {
        return Some(
            "are reports written by AI, which the new instance does not have. They were not copied",
        );
    }
    if ![Some("email"), Some("slack")].contains(&old.text("target_type")) {
        return Some(
            "go to a channel through an app that is connected to the old instance. They were not \
             copied: make them again with the address of an incoming webhook",
        );
    }
    let day = |day: &Value| day.as_str().is_some_and(|day| WEEKDAYS.contains(&day));
    let is_known = FREQUENCIES.contains(&old.any_text(&["frequency"]))
        && old.number("interval").unwrap_or(1) > 0
        && old.text("start_date").is_some()
        && old.list("byweekday").iter().all(day);
    (!is_known).then_some("have dates that the new instance does not know. They were not copied")
}

fn subscription(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.is("deleted") {
        return Vec::new();
    }
    let id = old.id("id");
    if let Some(reason) = unfit(old) {
        cx.notes.add(Warning, "", reason, &id);
        if is_on(old) {
            cx.todo(old, old.any_text(&["title"]), "", AGAIN);
        }
        return Vec::new();
    }
    let (to, had_erased) = cx.env.without_erased(old.any_text(&["target_value"]));
    if !is_slack(old) && had_erased {
        cx.notes.add(Warning, "", ERASED, &id);
        if to.is_empty() {
            return Vec::new();
        }
    }
    let channel = paused::channel(old.any_text(&["target_value"]));
    let mut note = None;
    if is_slack(old) {
        let reason = "go to a channel through an app that is connected to the old instance. They \
                      stay switched off until somebody enters the address of an incoming webhook";
        cx.notes.add(Warning, "", reason, &id);
        note = Some(format!("It went to {channel} in Slack. {SLACK}"));
        if is_on(old) {
            cx.todo(old, old.any_text(&["title"]), channel, SLACK);
        }
    } else if is_on(old) {
        cx.notes.add(Info, "", paused::NOTE, &id);
        note = Some(paused::REASON.to_owned());
    }
    if old.is("summary_enabled") {
        let reason = "have a summary written by AI, which the new instance leaves out";
        cx.notes.add(Info, "", reason, &id);
    }
    let chosen = cx.side(CHOSEN, "subscription_id", old).iter();
    let mut chosen: Vec<i64> = chosen
        .filter_map(|link| link.number("insight_id"))
        .collect();
    chosen.sort_unstable();
    let days = Some(old.get("byweekday"))
        .filter(|days| !old.list("byweekday").is_empty() && days.is_array());
    one(json!({
        "id": old.get("id"),
        "team_id": old.get("team_id"),
        "insight_id": old.get("insight_id"),
        "dashboard_id": old.get("dashboard_id"),
        "dashboard_export_insights": chosen,
        "title": old.text("title"),
        "target_type": old.get("target_type"),
        "target_value": if is_slack(old) { channel } else { &to },
        "frequency": old.get("frequency"),
        "interval": old.number("interval").unwrap_or(1),
        "count": old.get("count"),
        "byweekday": days,
        "bysetpos": old.get("bysetpos"),
        "start_date": old.get("start_date"),
        "until_date": old.get("until_date"),
        "next_delivery_date": old.get("next_delivery_date"),
        "enabled": false,
        "moved_note": note,
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
    }))
}

fn waiting(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let (to, had_erased) = cx.env.without_erased(old.any_text(&["target_value"]));
    let is_nobody = had_erased && to.is_empty();
    if !is_on(old) || unfit(old).is_some() || is_slack(old) || is_nobody {
        return Vec::new();
    }
    paused::row("subscriptions", &old.id("id"))
}
