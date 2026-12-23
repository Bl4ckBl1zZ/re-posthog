//! Alerts on insights with the people and channels that hear of them. They wait for the
//! cutover. In PostHog the channels are hog functions for an event of its own.

use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::destinations::{enabled, opened, template_of};
use super::paused;
use super::row::Old;
use super::tables::{AUTHOR, Cx, INSIGHT, Spec, TEAM, USER, given, one, side};
use super::write::{Need, PLAIN, Ref, Row, Target};
use crate::progress::Severity::{Info, Warning};

const ALERT: Ref = Ref {
    column: "alert_id",
    table: "alerts",
    to: ("id", "uuid"),
    need: Need::Always,
};

pub const SPECS: &[Spec] = &[
    Spec {
        source: "posthog_alertconfiguration",
        sides: &[side("posthog_threshold", "id", "threshold_id")],
        make: alert,
        target: Target {
            entity: "alerts",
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
        source: "posthog_alertconfiguration",
        sides: &[],
        make: waiting,
        target: paused::target("paused_alerts"),
    },
    Spec {
        source: "posthog_alertsubscription",
        sides: &[],
        make: subscriber,
        target: Target {
            entity: "alert_subscribers",
            table: "alert_subscribers",
            key: &["alert_id", "user_id"],
            refs: &[ALERT, USER],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_hogfunction",
        sides: &[],
        make: channel,
        target: Target {
            entity: "alert_destinations",
            table: "alert_destinations",
            refs: &[ALERT, AUTHOR],
            // Sealed with a new nonce each time.
            quiet: &["sealed_url"],
            ..PLAIN
        },
    },
];

/// Why an alert cannot work here as it is.
fn problem(old: &Old) -> Option<(&'static str, &'static str)> {
    if old.text("owner") == Some("platform") {
        return Some((
            "were moved to another part of PostHog, and their settings here may be old. They stay \
             switched off: compare them, then switch them on",
            "Its settings may be old, since PostHog had moved it. Compare them with the old \
             instance, then switch it on.",
        ));
    }
    let detector = given(old.get("detector_config"));
    if detector.is_some_and(|detector| !app_alerts::knows_detector(detector)) {
        return Some((
            "look for unusual values in a way that the new instance does not have. They stay \
             switched off until somebody chooses another one",
            "It looked for unusual values in a way that does not exist here. Choose another one, \
             then switch it on.",
        ));
    }
    None
}

fn alert(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let id = old.id("id");
    let mut note = None;
    if let Some((reason, todo)) = problem(old) {
        cx.notes.add(Warning, "", reason, &id);
        note = Some(todo);
        if old.is("enabled") {
            cx.todo(old, old.any_text(&["name"]), "", todo);
        }
    } else if old.is("enabled") {
        cx.notes.add(Info, "", paused::NOTE, &id);
        note = Some(paused::REASON);
    }
    if old.is("investigation_agent_enabled") {
        let reason = "are looked into by AI, which the new instance does not do";
        cx.notes.add(Info, "", reason, &id);
    }
    let threshold = cx.side("posthog_threshold", "id", old).first();
    let threshold = threshold.map(|threshold| {
        json!({
            "id": threshold.get("id"),
            "created_at": threshold.get("created_at"),
            "name": threshold.any_text(&["name"]),
            "configuration": threshold.or("configuration", json!({})),
        })
    });
    let interval = old.any_text(&["calculation_interval"]);
    let interval = Some(interval).filter(|name| app_alerts::INTERVALS.contains(name));
    one(json!({
        "id": id,
        "team_id": old.get("team_id"),
        "insight_id": old.get("insight_id"),
        "name": old.any_text(&["name"]),
        "condition": old.or("condition", json!({})),
        "threshold": threshold,
        "config": given(old.get("config")),
        "detector_config": given(old.get("detector_config")),
        "schedule_restriction": given(old.get("schedule_restriction")),
        "calculation_interval": interval.unwrap_or("daily"),
        "evaluation_delay_intervals": old.number("evaluation_delay_intervals").unwrap_or(0).clamp(0, 100),
        "schedule_start_time": old.text("schedule_start_time"),
        "skip_weekend": old.is("skip_weekend"),
        "enabled": false,
        "moved_note": note,
        "state": old.text("state").unwrap_or("Not firing"),
        "snoozed_until": old.get("snoozed_until"),
        "last_notified_at": old.get("last_notified_at"),
        "last_checked_at": old.get("last_checked_at"),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
    }))
}

fn waiting(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if !old.is("enabled") || problem(old).is_some() {
        return Vec::new();
    }
    paused::row("alerts", &old.id("id"))
}

fn subscriber(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.get("subscribed").as_bool() == Some(false) {
        return Vec::new();
    }
    one(json!({
        "alert_id": old.get("alert_configuration_id"),
        "user_id": old.get("user_id"),
    }))
}

const SLACK: &str =
    "Open the alert and enter the address of an incoming webhook for this channel in Slack.";

/// The events of alerts. Others, such as the end of one, have no message here.
const FIRES: [&str; 4] = [
    "$insight_alert_firing",
    "$insight_alert_incident_opened",
    "$logs_alert_firing",
    "$logs_alert_incident_opened",
];

/// The names of the events that a function waits for.
fn events(old: &Old) -> impl Iterator<Item = &str> {
    let events = old.get("filters")["events"]
        .as_array()
        .into_iter()
        .flatten();
    events.filter_map(|event| event["id"].as_str())
}

/// Whether a function tells of an alert on an insight or on logs, so it is not a destination.
pub fn is_channel(old: &Old) -> bool {
    old.text("type") == Some("internal_destination")
        && events(old)
            .any(|name| name.starts_with("$insight_alert_") || name.starts_with("$logs_alert_"))
}

fn channel(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.is("deleted") || !is_channel(old) {
        return Vec::new();
    }
    let id = old.id("id");
    let mut left = |reason| {
        cx.notes.add(Warning, &template_of(old), reason, &id);
        Vec::new()
    };
    if !enabled(old) {
        return left("were switched off, and channels of alerts cannot be off here. Not copied");
    }
    if !events(old).any(|name| FIRES.contains(&name)) {
        return left(
            "only tell when an alert ends or breaks. The new instance tells that in the channels \
             that hear of its start, or not at all. Not copied",
        );
    }
    let properties = old.get("filters")["properties"].as_array();
    let alert = properties.into_iter().flatten().find_map(|property| {
        let value = &property["value"];
        let value = value.as_str().or_else(|| value.get(0)?.as_str());
        let value = value.filter(|_| property["key"] == "alert_id")?;
        value.parse::<Uuid>().ok()
    });
    let Some(alert) = alert else {
        return left("tell of all alerts at once. Add the channel to each alert that needs it");
    };
    let (kind, field) = match old.any_text(&["template_id"]) {
        "template-webhook" => ("webhook", "url"),
        "template-slack" => ("slack", ""),
        "template-discord" => ("discord", "webhookUrl"),
        "template-microsoft-teams" => ("teams", "webhookUrl"),
        _ => return left("use a service that alerts here do not have. Not copied"),
    };
    let inputs: Map<String, Value> = match opened(&cx.env.field_keys, old) {
        Ok(inputs) => inputs,
        Err(reason) => return left(reason),
    };
    if kind == "slack" {
        left(
            "post through an app that is connected to the old instance. They are at the alert, and \
             get nothing until somebody enters the address of an incoming webhook",
        );
        let channel = inputs
            .get("channel")
            .and_then(|input| input["value"].as_str());
        let channel = paused::channel(channel.unwrap_or_default());
        cx.todo(old, old.any_text(&["name"]), channel, SLACK);
        return one(json!({
            "id": id,
            "alert_id": alert,
            "type": kind,
            "sealed_url": null,
            // Until there is an address.
            "host": channel,
            "created_by": old.get("created_by_id"),
            "created_at": old.time(&["created_at"]),
        }));
    }
    let address = inputs.get(field).and_then(|input| input["value"].as_str());
    // One that is made of the event cannot be used.
    let address = address.filter(|address| !address.contains('{'));
    let address = address.and_then(|address| reqwest::Url::parse(address.trim()).ok());
    let Some((address, host)) = address.and_then(|url| {
        let host = url.host_str()?.to_owned();
        Some((url, host))
    }) else {
        return left("have no address that can be used. Not copied");
    };
    let headers = |name: &str| {
        let headers = inputs
            .get(name)
            .and_then(|input| input["value"].as_object());
        let own = |name: &str| !["content-type", "x-posthog-webhook-version"].contains(&name);
        headers.is_some_and(|headers| headers.keys().any(|name| own(&name.to_lowercase())))
    };
    let signs = inputs
        .get("signing_secret")
        .is_some_and(|input| input["value"] != "");
    if headers("headers") || headers("secret_headers") || signs {
        let reason = "send headers of their own or sign the message. Alerts here do neither, so \
                      check that the receiver takes them";
        cx.notes.add(Warning, &template_of(old), reason, &id);
    }
    let sealed = cx
        .env
        .secrets
        .seal_text(app_alerts::URL_PURPOSE, address.as_str());
    one(json!({
        "id": id,
        "alert_id": alert,
        "type": kind,
        "sealed_url": sealed,
        "host": host,
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
    }))
}
