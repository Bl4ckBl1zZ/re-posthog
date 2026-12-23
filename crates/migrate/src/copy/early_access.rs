//! Early access features. Who has joined is a property of the person and in the flag.

use serde_json::{Value, json};

use super::row::Old;
use super::tables::{AUTHOR, Cx, Spec, TEAM, one};
use super::write::{Need, PLAIN, Ref, Row, Target};
use crate::progress::Severity::Warning;

const STAGES: [&str; 6] = [
    "draft",
    "concept",
    "alpha",
    "beta",
    "general-availability",
    "archived",
];

pub const SPECS: &[Spec] = &[Spec {
    source: "posthog_earlyaccessfeature",
    sides: &[],
    make: feature,
    target: Target {
        entity: "early_access_features",
        table: "early_access_features",
        refs: &[
            TEAM,
            Ref {
                column: "flag_id",
                table: "feature_flags",
                to: ("id", "bigint"),
                need: Need::Never,
            },
            AUTHOR,
        ],
        ..PLAIN
    },
}];

fn feature(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let id = old.id("id");
    let mut stage = old.any_text(&["stage"]);
    if !STAGES.contains(&stage) {
        let reason = "have a stage that the new instance does not know. They are drafts now";
        cx.notes.add(Warning, "stage", reason, &id);
        stage = "draft";
    }
    let payload = Some(old.get("payload")).filter(|payload| payload.is_object());
    one(json!({
        "id": id,
        "team_id": old.get("team_id"),
        "flag_id": old.get("feature_flag_id"),
        "name": old.text("name").unwrap_or("Untitled"),
        "description": old.any_text(&["description"]),
        "stage": stage,
        "documentation_url": old.any_text(&["documentation_url"]),
        "image_url": old.any_text(&["image_url"]),
        "payload": payload.cloned().unwrap_or(Value::Object(Default::default())),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
    }))
}
