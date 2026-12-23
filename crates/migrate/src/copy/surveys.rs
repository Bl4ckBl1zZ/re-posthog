//! Surveys. Their answers are events, and the flags that choose the people are copied with
//! the other flags.

use serde_json::{Value, json};

use super::row::Old;
use super::tables::{AUTHOR, Cx, Spec, TEAM, given, is_blank, one, side};
use super::write::{Need, PLAIN, Ref, Row, Target};
use crate::progress::Severity::{Info, Warning};

const TABLE: &str = "posthog_survey";
const ACTIONS: &str = "posthog_survey_actions";

const fn maybe(column: &'static str, table: &'static str) -> Ref {
    Ref {
        column,
        table,
        to: ("id", "bigint"),
        need: Need::Never,
    }
}

pub const SPECS: &[Spec] = &[
    Spec {
        source: TABLE,
        sides: &[
            side(TABLE, "name", "name"),
            side(ACTIONS, "survey_id", "id"),
        ],
        make: survey,
        target: Target {
            entity: "surveys",
            table: "surveys",
            refs: &[
                TEAM,
                maybe("linked_flag_id", "feature_flags"),
                maybe("targeting_flag_id", "feature_flags"),
                maybe("internal_targeting_flag_id", "feature_flags"),
                maybe("linked_insight_id", "insights"),
                AUTHOR,
            ],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_surveyresponsearchive",
        sides: &[],
        make: archived,
        target: Target {
            entity: "survey_response_archives",
            table: "survey_response_archives",
            key: &["team_id", "response_uuid"],
            refs: &[
                TEAM,
                Ref {
                    column: "survey_id",
                    table: "surveys",
                    to: ("id", "uuid"),
                    need: Need::Always,
                },
            ],
            ..PLAIN
        },
    },
];

fn survey(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let id = old.id("id");
    // Names are unique here. The first one keeps it.
    let mut name = old.text("name").unwrap_or("Untitled").to_owned();
    let mut same = cx.side(TABLE, "name", old).iter();
    if same.any(|other| other.number("team_id") == old.number("team_id") && other.id("id") < id) {
        name = format!("{name} ({})", id.get(..8).unwrap_or(&id));
    }
    // The links to actions are in a table of their own there.
    let links = cx.side(ACTIONS, "survey_id", old).iter();
    let mut actions: Vec<i64> = links.filter_map(|link| link.number("action_id")).collect();
    actions.sort_unstable();
    let mut conditions = given(old.get("conditions")).cloned();
    if !actions.is_empty() {
        let values: Vec<Value> = actions.iter().map(|id| json!({"id": id})).collect();
        let all = conditions.get_or_insert_with(|| json!({}));
        if let Some(all) = all.as_object_mut() {
            all.insert("actions".to_owned(), json!({"values": values}));
        }
    }
    let is_open = old.text("end_date").is_none() && !old.is("archived");
    let has_samples = ["response_sampling_limit", "response_sampling_daily_limits"]
        .iter()
        .any(|name| !is_blank(old.get(name)));
    if has_samples && is_open {
        let reason = "are shown to a part of the people on each day, which the new instance does \
                      not do. They are shown to all: change that before the cutover if it is too many";
        cx.notes.add(Warning, "sampling", reason, &id);
    }
    if old.is("is_publicly_shareable") || old.text("type") == Some("external_survey") {
        let reason = "have a page of their own. Links to it lead to the old instance until its \
                      address is moved";
        cx.notes.add(Info, "", reason, &id);
    }
    let schedule = old.text("schedule");
    let schedule = schedule.filter(|name| ["once", "recurring", "always"].contains(name));
    let limit = old.number("responses_limit").filter(|limit| *limit > 0);
    let partial = old.get("enable_partial_responses").as_bool();
    one(json!({
        "id": id,
        "team_id": old.get("team_id"),
        "name": name,
        "description": old.any_text(&["description"]),
        "type": old.text("type").unwrap_or("popover"),
        "questions": given(old.get("questions")),
        "conditions": conditions,
        "appearance": given(old.get("appearance")),
        "translations": given(old.get("translations")),
        "base_language": old.text("base_language").unwrap_or("en"),
        "form_content": given(old.get("form_content")),
        "linked_flag_id": old.get("linked_flag_id"),
        "targeting_flag_id": old.get("targeting_flag_id"),
        "internal_targeting_flag_id": old.get("internal_targeting_flag_id"),
        "linked_insight_id": old.get("linked_insight_id"),
        "schedule": schedule,
        "iteration_count": old.get("iteration_count"),
        "iteration_frequency_days": old.get("iteration_frequency_days"),
        "repeat_until_stopped": old.is("repeat_until_stopped"),
        "current_iteration": old.get("current_iteration"),
        "current_iteration_start_date": old.get("current_iteration_start_date"),
        "enable_partial_responses": partial,
        "responses_limit": limit,
        "start_date": old.get("start_date"),
        "end_date": old.get("end_date"),
        "archived": old.is("archived"),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}

fn archived(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    one(json!({
        "team_id": old.get("team_id"),
        "survey_id": old.get("survey_id"),
        "response_uuid": old.get("response_uuid"),
        "archived_at": old.time(&["archived_at"]),
    }))
}
