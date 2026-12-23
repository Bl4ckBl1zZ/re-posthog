//! Prompts of AI products with all their versions, and the labels that programs fetch.

use serde_json::json;

use super::row::Old;
use super::tables::{AUTHOR, Cx, Spec, TEAM, given, is_blank, one, side};
use super::write::{Need, PLAIN, Ref, Row, Target};
use crate::progress::Severity::Warning;

pub const SPECS: &[Spec] = &[
    Spec {
        source: "posthog_llmprompt",
        sides: &[side("posthog_llmpromptdependency", "prompt_id", "id")],
        make: prompt,
        target: Target {
            entity: "ai_prompts",
            table: "ai_prompts",
            refs: &[TEAM, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_llmpromptlabel",
        sides: &[],
        make: label,
        target: Target {
            entity: "ai_prompt_labels",
            table: "ai_prompt_labels",
            key: &["team_id", "prompt_name", "label"],
            refs: &[
                TEAM,
                Ref {
                    column: "prompt_id",
                    table: "ai_prompts",
                    to: ("id", "uuid"),
                    need: Need::Always,
                },
            ],
            ..PLAIN
        },
    },
];

fn prompt(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.is("deleted") {
        return Vec::new();
    }
    let id = old.id("id");
    if !cx
        .side("posthog_llmpromptdependency", "prompt_id", old)
        .is_empty()
    {
        let reason = "contain other prompts. The new instance does not put them in: programs get \
                      the reference as it is written";
        cx.notes.add(Warning, "", reason, &id);
    }
    let config = given(old.get("config")).filter(|config| config.is_object() && !is_blank(config));
    one(json!({
        "id": id,
        "team_id": old.get("team_id"),
        "name": old.get("name"),
        "version": old.number("version").unwrap_or(1),
        "prompt": old.or("prompt", json!("")),
        "config": config,
        "description": old.text("version_description"),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
    }))
}

fn label(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    one(json!({
        "team_id": old.get("team_id"),
        "prompt_name": old.get("prompt_name"),
        "label": old.get("name"),
        "prompt_id": old.get("prompt_id"),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}
