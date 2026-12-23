//! Surveys. The answers are events. That somebody has answered is a property of the person,
//! which the internal flag of the survey reads: ids and flags stay, so nobody is asked twice.

use chrono::{Duration, Utc};
use serde_json::{Value, json};

use super::row::Old;
use super::tables::{AUTHOR, Cx, Spec, TEAM, given, one, side};
use super::write::{Need, PLAIN, Ref, Row, Target};
use crate::progress::Severity::{Info, Warning};

const TABLE: &str = "posthog_survey";
const ACTIONS: &str = "posthog_survey_actions";

const fn flag(column: &'static str) -> Ref {
    Ref {
        column,
        table: "feature_flags",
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
                flag("linked_flag_id"),
                flag("targeting_flag_id"),
                flag("internal_targeting_flag_id"),
                Ref {
                    column: "linked_insight_id",
                    table: "insights",
                    to: ("id", "bigint"),
                    need: Need::Never,
                },
                AUTHOR,
            ],
            // Both change by themselves.
            quiet: &["current_iteration", "current_iteration_start_date"],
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
    let above_zero = |name: &str| old.number(name).filter(|number| *number > 0);
    let object = |name: &str| given(old.get(name)).filter(|value| value.is_object());
    let is_one_of = |name: &str, known: &[&'static str]| {
        let text = old.text(name)?;
        known.iter().copied().find(|known| *known == text)
    };

    let kinds = ["popover", "widget", "api", "external_survey"];
    let kind = is_one_of("type", &kinds).unwrap_or_else(|| {
        let reason = "have a type that the new instance does not know. They are for your own code \
                      now";
        cx.notes.add(Warning, "type", reason, &id);
        "api"
    });

    // The old instance repeats these whatever their schedule says, unless they always show.
    let every = above_zero("iteration_frequency_days");
    let count = above_zero("iteration_count");
    let schedule = is_one_of("schedule", &["once", "recurring", "always"]).unwrap_or("once");
    let forever = schedule == "recurring" && old.is("repeat_until_stopped");
    let repeats = schedule != "always" && every.is_some() && (count.is_some() || forever);
    let schedule = match schedule {
        "always" => "always",
        _ if repeats => "recurring",
        _ => "once",
    };
    // Nobody could change one that has these: a page of its own knows nobody.
    let is_page = kind == "external_survey";
    let linked = |name: &str| (!is_page).then(|| old.get(name).clone());

    if is_page {
        let reason = "have a page of their own. Links to it lead to the old instance until its \
                      address is moved";
        cx.notes.add(Info, "", reason, &id);
    }

    let repeating = |value: Value| if repeats { value } else { Value::Null };

    let pace = above_zero("response_sampling_limit")
        .zip(above_zero("response_sampling_interval"))
        .zip(is_one_of(
            "response_sampling_interval_type",
            &["day", "week", "month"],
        ))
        .zip(given(old.get("response_sampling_start_date")));
    if ["headline_summary", "question_summaries"]
        .iter()
        .any(|name| {
            given(old.get(name)).is_some_and(|value| *value != json!({}) && *value != json!(""))
        })
    {
        let reason = "have summaries by AI, which are not copied";
        cx.notes.add(Info, "summaries", reason, &id);
    }

    // Names are unique here. The first one keeps it.
    let mut name = old.text("name").unwrap_or("Untitled").to_owned();
    let mut same = cx.side(TABLE, "name", old).iter();
    if same.any(|other| other.number("team_id") == old.number("team_id") && other.id("id") < id) {
        name = format!("{name} ({})", id.get(..8).unwrap_or(&id));
    }
    one(json!({
        "id": id,
        "team_id": old.get("team_id"),
        "name": name,
        "description": old.any_text(&["description"]),
        "type": kind,
        "questions": given(old.get("questions")).filter(|value| value.is_array()),
        "conditions": (!is_page).then(|| conditions(cx, old)),
        "appearance": object("appearance"),
        "translations": object("translations"),
        "base_language": old.text("base_language").unwrap_or("en"),
        "form_content": object("form_content"),
        "linked_flag_id": linked("linked_flag_id"),
        "targeting_flag_id": linked("targeting_flag_id"),
        "internal_targeting_flag_id": old.get("internal_targeting_flag_id"),
        "linked_insight_id": old.get("linked_insight_id"),
        "schedule": schedule,
        "iteration_count": repeating(json!(count.filter(|_| !forever))),
        "iteration_frequency_days": repeating(json!(every)),
        "repeat_until_stopped": forever && repeats,
        "current_iteration": repeating(old.get("current_iteration").clone()),
        "current_iteration_start_date":
            repeating(old.get("current_iteration_start_date").clone()),
        "enable_partial_responses": old.is("enable_partial_responses"),
        "responses_limit": above_zero("responses_limit"),
        "response_sampling_limit": pace.map(|(((limit, _), _), _)| limit),
        "response_sampling_interval": pace.map(|(((_, interval), _), _)| interval),
        "response_sampling_interval_type": pace.map(|((_, kind), _)| kind),
        "response_sampling_start_date": pace.map(|(_, start)| start),
        "enable_iframe_embedding": old.is("enable_iframe_embedding"),
        "start_date": old.get("start_date"),
        "end_date": old.get("end_date"),
        "resumed_at": resumed(old, every.filter(|_| repeats), count.filter(|_| !forever)),
        "archived": old.is("archived"),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}

/// One that still runs after its last repeat goes on, as it does at the source.
fn resumed(old: &Old, every: Option<i64>, count: Option<i64>) -> Option<Value> {
    if given(old.get("end_date")).is_some() {
        return None;
    }
    let days = every?.checked_mul(count?)?;
    let end = old
        .moment("start_date")?
        .checked_add_signed(Duration::try_days(days)?)?;
    (end < Utc::now()).then(|| json!(end))
}

/// Actions are in a table of their own. The conditions can name old ones.
fn conditions(cx: &Cx<'_>, old: &Old) -> Value {
    let mut conditions = old.get("conditions").clone();
    let mut actions: Vec<i64> = cx
        .side(ACTIONS, "survey_id", old)
        .iter()
        .filter_map(|link| link.number("action_id"))
        .collect();
    actions.sort_unstable();
    if actions.is_empty() {
        let stored = conditions["actions"]["values"].as_array();
        let stored = stored.into_iter().flatten();
        actions = stored.filter_map(|action| action["id"].as_i64()).collect();
    }
    if !conditions.is_object() {
        if actions.is_empty() {
            return Value::Null;
        }
        conditions = json!({});
    }
    if !actions.is_empty() {
        let actions: Vec<Value> = actions.iter().map(|id| json!({"id": id})).collect();
        conditions["actions"] = json!({"values": actions});
    }
    conditions
}

fn archived(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    one(json!({
        "team_id": old.get("team_id"),
        "survey_id": old.get("survey_id"),
        "response_uuid": old.get("response_uuid"),
        "archived_at": old.time(&["archived_at"]),
    }))
}
