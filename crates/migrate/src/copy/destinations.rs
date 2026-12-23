//! Destinations of events, which are hog functions in PostHog. Those made from a template
//! that we have too are copied and wait for the cutover. Code is never copied.

use std::collections::HashMap;

use app_core::network::Network;
use app_destinations::filters::Filter;
use app_destinations::templates;
use serde_json::{Map, Value, json};

use super::alerts::is_channel;
use super::paused;
use super::row::Old;
use super::tables::{AUTHOR, Cx, ERASED, Spec, TEAM, is_blank, one, side};
use super::write::{PLAIN, Row, Target};
use crate::crypto::{KeyRing, Opened};
use crate::progress::Severity::{Blocker, Info, Warning};

const TEMPLATES: &str = "posthog_hogfunctiontemplate";

pub const SPECS: &[Spec] = &[
    Spec {
        source: "posthog_hogfunction",
        sides: &[side(TEMPLATES, "template_id", "template_id")],
        make: destination,
        target: Target {
            entity: "destinations",
            table: "destinations",
            refs: &[TEAM, AUTHOR],
            // Sealed with a new nonce each time.
            quiet: &["secret_inputs", "updated_at", "moved_note"],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_hogfunction",
        sides: &[],
        make: waiting,
        target: paused::target("paused_destinations"),
    },
];

pub fn enabled(old: &Old) -> bool {
    old.is("enabled") && !old.is("deleted")
}

/// Templates of PostHog that `convert` knows.
pub const OUR_TEMPLATES: [&str; 6] = [
    "native-webhook",
    "template-discord",
    "template-email",
    "template-microsoft-teams",
    "template-slack",
    "template-webhook",
];

pub fn template_of(old: &Old) -> String {
    template_name(old.any_text(&["template_id"]))
}

/// The name of a template for a finding. Never what somebody has typed.
pub fn template_name(name: &str) -> String {
    let is_name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c);
    if name.is_empty() || name.len() > 100 || !name.chars().all(is_name) {
        return "own code".to_owned();
    }
    name.to_owned()
}

/// All inputs, also the secret ones: `{"url": {"value": ..}}`.
pub fn opened(keys: &KeyRing, old: &Old) -> Result<Map<String, Value>, &'static str> {
    let mut inputs = old.get("inputs").as_object().cloned().unwrap_or_default();
    let Some(sealed) = old.text("encrypted_inputs") else {
        return Ok(inputs);
    };
    let text = match keys.open(sealed) {
        Ok(Opened::Plaintext) => sealed.to_owned(),
        Ok(Opened::Decrypted { plain, .. }) => plain.expose().to_owned(),
        Err(_) => {
            return Err("have secret inputs that no given key opens. Not copied");
        }
    };
    let secret: Option<Value> = serde_json::from_str(&text).ok();
    match secret {
        Some(Value::Object(secret)) => inputs.extend(secret),
        Some(Value::Null) => {}
        _ => return Err("have secret inputs that cannot be read. Not copied"),
    }
    Ok(inputs)
}

/// Why a destination cannot be started as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Problem {
    finding: &'static str,
    /// What somebody has to do, for the page and for the list.
    todo: &'static str,
}

/// A destination as we have it.
struct Converted {
    template: &'static str,
    inputs: Map<String, Value>,
    secret: Map<String, Value>,
    /// Why it cannot be started as it is. Somebody has to change it first.
    problem: Option<Problem>,
    hints: Vec<&'static str>,
}

const SLACK: Problem = Problem {
    finding: "post through an app that is connected to the old instance. They stay switched off \
              until somebody enters the address of an incoming webhook",
    todo: "Enter the address of an incoming webhook for its channel in Slack, save, then switch it on.",
};
const UNKNOWN: Problem = Problem {
    finding: "use something in their texts or filters that the new instance does not understand. \
              They stay switched off: open them and correct it",
    todo: "Something in its texts or filters does not exist here. Correct it, send a test, then \
           switch it on.",
};
const NOBODY: Problem = Problem {
    finding: "went only to somebody who has deleted their account here. They stay switched off",
    todo: "It went only to somebody who has deleted their account. Enter another address, then \
           switch it on, or delete it.",
};
const SIGNED: Problem = Problem {
    finding: "are signed in a way that the new instance does not have. They stay switched off, \
              since the receiver would refuse them",
    todo: "Its requests were signed in a way that does not exist here. Enter a signing secret for \
           Standard Webhooks and change the receiver, then switch it on.",
};
const ONLY_HTML: Problem = Problem {
    finding: "are written in HTML only. They stay switched off until somebody writes a text",
    todo: "Its mail was in HTML only. Write a text, then switch it on.",
};
const OTHER_SOURCE: Problem = Problem {
    finding: "wait for something else than events. They stay switched off",
    todo: "It waited for something else than events. Choose the events, then switch it on.",
};
const MAPPED: Problem = Problem {
    finding: "send different messages for different events. The new instance has one message for \
              each destination: they stay switched off",
    todo: "It had different messages for different events. Make one destination for each, then \
           delete this one or switch it on.",
};
const LIMITED: Problem = Problem {
    finding: "are limited to fewer messages than events, which the new instance cannot do. They \
              stay switched off, or they would send one for each event",
    todo: "It sent fewer messages than events. Here it sends one for each event: choose fewer \
           events, then switch it on.",
};
const OTHER_SERVICE: &str = "Not copied: there is no template for this service here. Make it again as a webhook or \
                             an HTTP request.";

/// The text with our kind of brackets, if it only names fields: `{{ person.name }}`.
fn liquid(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("{{") {
        let (before, from) = rest.split_at(at);
        let (path, after) = from.strip_prefix("{{")?.split_once("}}")?;
        let path = path.trim();
        let is_path = |c: char| c.is_ascii_alphanumeric() || "_.$".contains(c);
        if path.is_empty() || !path.chars().all(is_path) {
            return None;
        }
        out.push_str(&plain(before));
        out.push_str(&format!("{{{path}}}"));
        rest = after;
    }
    if text.contains("{%") {
        return None;
    }
    out.push_str(&plain(rest));
    Some(out)
}

/// Text in which brackets are only brackets.
fn plain(text: &str) -> String {
    text.replace('{', "\\{").replace('}', "\\}")
}

fn texts(value: &Value, change: &dyn Fn(&str) -> Option<String>) -> Option<Value> {
    Some(match value {
        Value::String(text) => Value::String(change(text)?),
        Value::Array(items) => {
            let items = items.iter().map(|item| texts(item, change));
            Value::Array(items.collect::<Option<_>>()?)
        }
        Value::Object(map) => {
            let map = map
                .iter()
                .map(|(name, value)| Some((name.clone(), texts(value, change)?)));
            Value::Object(map.collect::<Option<_>>()?)
        }
        other => other.clone(),
    })
}

/// The value of an input in our template language.
fn input(inputs: &Map<String, Value>, name: &str) -> Option<Value> {
    let input = inputs.get(name)?;
    let value = &input["value"];
    match &input["templating"] {
        Value::Null => Some(value.clone()),
        Value::String(kind) if kind == "hog" => Some(value.clone()),
        Value::String(kind) if kind == "liquid" => texts(value, &liquid),
        _ => texts(value, &|text| Some(plain(text))),
    }
}

/// None: we have nothing like its template.
fn convert(old: &Old, given: &Map<String, Value>) -> Option<Converted> {
    let mut made = Converted {
        template: "",
        inputs: Map::new(),
        secret: Map::new(),
        problem: None,
        hints: Vec::new(),
    };
    let mut lost = false;
    // From the names there to those here.
    let mut take = |made: &mut Converted, names: &[(&str, &str)]| {
        for (from, to) in names {
            match input(given, from) {
                Some(value) if !is_blank(&value) => {
                    made.inputs.insert((*to).to_owned(), value);
                }
                None if given.contains_key(*from) => lost = true,
                _ => {}
            }
        }
    };
    match old.any_text(&["template_id"]) {
        "template-webhook" | "native-webhook" => {
            made.template = "webhook";
            let names = [("url", "url"), ("method", "method"), ("body", "body")];
            take(&mut made, &names);
            take(&mut made, &[("headers", "headers")]);
            let mut kind = None;
            if let Some(Value::Object(headers)) = made.inputs.get_mut("headers") {
                headers.retain(|name, value| {
                    let is_kind = name.eq_ignore_ascii_case("content-type");
                    if is_kind {
                        kind = value.as_str().map(str::to_owned);
                    }
                    !is_kind
                });
            }
            // A text is sent as it is there, and other types than JSON need one.
            let kind = kind.unwrap_or_else(|| "application/json".to_owned());
            let is_text = made.inputs.get("body").is_some_and(Value::is_string);
            if is_text {
                made.template = "http";
                let body = made.inputs.remove("body").unwrap_or_default();
                made.inputs.insert("text".to_owned(), body);
                made.inputs.insert("content_type".to_owned(), json!(kind));
            } else if !kind.to_lowercase().starts_with("application/json") {
                made.problem = Some(UNKNOWN);
            }
            // Used as they are, here and there.
            for name in ["secret_headers", "signing_secret"] {
                let value = given.get(name).map(|input| &input["value"]);
                if let Some(value) = value.filter(|value| !is_blank(value)) {
                    made.secret.insert(name.to_owned(), value.clone());
                }
            }
            let format = given.get("signing_format").map(|input| &input["value"]);
            let is_other = format.is_some_and(|format| format == "hmac_sha256");
            if made.secret.contains_key("signing_secret") && (is_other || is_text) {
                made.secret.remove("signing_secret");
                made.problem = Some(SIGNED);
            }
        }
        "template-discord" => {
            made.template = "discord";
            take(&mut made, &[("webhookUrl", "url"), ("content", "text")]);
            let mentions = given.get("allowedMentions").map(|input| &input["value"]);
            if mentions.is_some_and(|value| !is_blank(value) && value != "none") {
                made.hints
                    .push("can mention people and roles. The new instance never does");
            }
        }
        "template-microsoft-teams" => {
            made.template = "teams";
            take(&mut made, &[("webhookUrl", "url"), ("text", "text")]);
        }
        "template-slack" => {
            made.template = "slack";
            take(&mut made, &[("text", "text"), ("blocks", "blocks")]);
            made.problem = Some(SLACK);
        }
        "template-email" => {
            made.template = "email";
            // The default of this input is Liquid, also if it does not say so.
            let mut given = given.clone();
            if let Some(Value::Object(input)) = given.get_mut("email") {
                input.entry("templating").or_insert(json!("liquid"));
            }
            let mail = given.get("email").map(|input| &input["value"]);
            let field = |name: &str| {
                let value = mail.map(|mail| &mail[name]).unwrap_or(&Value::Null);
                let value = value.get("email").unwrap_or(value);
                value.as_str().unwrap_or_default().trim().to_owned()
            };
            for (name, to) in [("to", "to"), ("subject", "subject"), ("text", "text")] {
                match liquid(&field(name)) {
                    Some(text) if !text.is_empty() => {
                        made.inputs.insert(to.to_owned(), json!(text));
                    }
                    Some(_) => {}
                    None => lost = true,
                }
            }
            if !field("html").is_empty() {
                made.hints
                    .push("have a version in HTML. The new instance only sends the text");
            }
            if !field("cc").is_empty() || !field("bcc").is_empty() {
                made.hints.push(
                    "have more recipients as copies, who get nothing. Add them to the others",
                );
            }
            if !made.inputs.contains_key("text") {
                made.problem = Some(ONLY_HTML);
            }
        }
        _ => return None,
    }
    if lost {
        made.problem = made.problem.or(Some(UNKNOWN));
    }
    let template = templates::find(made.template)?;
    // Secret here, though not there.
    for field in template.inputs.iter().filter(|field| field.secret) {
        let Some(value) = made.inputs.remove(field.key) else {
            continue;
        };
        if value.as_str().is_some_and(|text| text.contains('{')) {
            made.problem = made.problem.or(Some(UNKNOWN));
            continue;
        }
        made.secret.insert(field.key.to_owned(), value);
    }
    let mut all = made.inputs.clone();
    all.extend(made.secret.clone());
    // Whether private addresses are allowed is a setting that sending looks at.
    // Which addresses may be called is a setting of the new server, checked when it sends.
    let network = Network {
        any: true,
        ..Network::default()
    };
    if made.problem.is_none() && template.check(&all, &network).is_err() {
        made.problem = Some(UNKNOWN);
    }
    if made.problem.is_none() {
        made.problem = unfit(old);
    }
    Some(made)
}

/// What the function has around its template.
fn unfit(old: &Old) -> Option<Problem> {
    let filters = old.get("filters");
    if filters["source"]
        .as_str()
        .is_some_and(|name| !["events", "internal-events"].contains(&name))
    {
        return Some(OTHER_SOURCE);
    }
    if !is_blank(old.get("mappings")) {
        return Some(MAPPED);
    }
    if !is_blank(old.get("masking")) {
        return Some(LIMITED);
    }
    let ids = filters["actions"].as_array().into_iter().flatten();
    let ids = ids.filter_map(|action| {
        let id = &action["id"];
        id.as_i64().or_else(|| id.as_str()?.trim().parse().ok())
    });
    // Only the form counts here, so any step does.
    let actions: HashMap<i64, Value> = ids
        .map(|id| (id, json!([{"event": "$pageview"}])))
        .collect();
    let is_known = Filter::parse(&filter_of(old), &actions, &Value::Null).is_ok();
    (!is_known).then_some(UNKNOWN)
}

fn filter_of(old: &Old) -> Value {
    let mut filters = old.get("filters").as_object().cloned().unwrap_or_default();
    // Not the compiled code.
    const OURS: [&str; 4] = ["events", "actions", "properties", "filter_test_accounts"];
    filters.retain(|name, value| OURS.contains(&name.as_str()) && !value.is_null());
    Value::Object(filters)
}

/// Also those that only tell of issues, which are destinations here.
fn is_destination(old: &Old) -> bool {
    if old.text("type") == Some("internal_destination") {
        let events = old.get("filters")["events"].as_array();
        let is_ours = |event: &Value| {
            event["id"]
                .as_str()
                .is_some_and(app_destinations::is_internal)
        };
        return events.is_some_and(|events| !events.is_empty() && events.iter().all(is_ours));
    }
    [None, Some("destination")].contains(&old.text("type"))
}

fn destination(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.is("deleted") || is_channel(old) {
        return Vec::new();
    }
    let (id, name) = (old.id("id"), template_of(old));
    let severity = if old.is("enabled") { Warning } else { Info };
    let mut left = |severity, reason| {
        cx.notes.add(severity, &name, reason, &id);
        Vec::new()
    };
    match old.text("type") {
        _ if is_destination(old) => {}
        Some("internal_destination") => {
            return left(
                severity,
                "tell of things inside PostHog that the new instance does not tell of. Not copied",
            );
        }
        Some("transformation") => {
            return left(
                severity,
                "change events when they arrive, which the new instance does not do. Not copied",
            );
        }
        _ => {
            return left(
                severity,
                "run in the browser of visitors or elsewhere. The new instance has nothing like \
                 it. Not copied",
            );
        }
    }
    let inputs = match opened(&cx.env.field_keys, old) {
        Ok(inputs) => inputs,
        Err(reason) => return left(Blocker, reason),
    };
    let Some(mut made) = convert(old, &inputs) else {
        let reason = "send to a service for which the new instance has no template. Not copied: \
                      make them again as a webhook or an HTTP request";
        left(severity, reason);
        if old.is("enabled") {
            cx.todo(old, old.any_text(&["name"]), &name, OTHER_SERVICE);
        }
        return Vec::new();
    };
    let to = made.inputs.get("to").and_then(Value::as_str);
    let to = to.map(|to| cx.env.without_erased(to));
    if made.template == "email"
        && let Some((to, true)) = to
    {
        left(Warning, ERASED);
        if to.is_empty() {
            made.problem = made.problem.or(Some(NOBODY));
        }
        made.inputs.insert("to".to_owned(), json!(to));
    }
    if let Some(problem) = made.problem {
        left(severity, problem.finding);
    } else if old.is("enabled") {
        left(Info, paused::NOTE);
    }
    for hint in &made.hints {
        left(Info, hint);
    }
    let code = old.any_text(&["hog"]).trim();
    let mut known = cx.side(TEMPLATES, "template_id", old).iter();
    let has_own =
        !code.is_empty() && known.len() > 0 && !known.any(|t| t.any_text(&["code"]).trim() == code);
    if has_own {
        let reason = "have code that differs from their template, from an older version or by \
                      hand. Only their inputs were copied: compare a message of each";
        cx.notes.add(Warning, &name, reason, &id);
    }
    let sealed = (!made.secret.is_empty()).then(|| {
        let text = Value::Object(made.secret).to_string();
        cx.env
            .secrets
            .seal_text(&format!("destination:{id}"), &text)
    });
    let slack = inputs
        .get("channel")
        .and_then(|input| input["value"].as_str());
    let slack = slack.map(paused::channel).unwrap_or_default();
    let note = match made.problem {
        Some(problem) => {
            if old.is("enabled") {
                cx.todo(old, old.any_text(&["name"]), slack, problem.todo);
            }
            let channel = match (problem == SLACK, slack) {
                (true, name) if !name.is_empty() => format!("It posted to {name}. "),
                _ => String::new(),
            };
            Some(format!("{channel}{}", problem.todo))
        }
        None => old.is("enabled").then(|| paused::REASON.to_owned()),
    };
    one(json!({
        "id": id,
        "team_id": old.get("team_id"),
        "name": old.text("name").unwrap_or("Untitled"),
        "description": old.any_text(&["description"]),
        "template_id": made.template,
        "inputs": made.inputs,
        "secret_inputs": sealed,
        "filters": filter_of(old),
        "enabled": false,
        "moved_note": note,
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}

fn waiting(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if !enabled(old) || !is_destination(old) {
        return Vec::new();
    }
    let made = opened(&cx.env.field_keys, old).ok();
    let made = made.and_then(|inputs| convert(old, &inputs));
    let is_unfit = made.is_none_or(|made| {
        let to = made.inputs.get("to").and_then(Value::as_str);
        let left = to.map(|to| cx.env.without_erased(to));
        made.problem.is_some()
            || made.template == "email" && left.is_some_and(|(to, had)| had && to.is_empty())
    });
    if is_unfit {
        return Vec::new();
    }
    paused::row("destinations", &old.id("id"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old(value: Value) -> Old {
        Old(value.as_object().cloned().unwrap_or_default())
    }

    fn converted(value: Value) -> Option<Converted> {
        let old = old(value);
        let inputs = old.get("inputs").as_object().cloned().unwrap_or_default();
        convert(&old, &inputs)
    }

    #[test]
    fn liquid_with_names_only_becomes_ours() {
        let text = liquid("Hi {{ person.properties.$name }}, {x}");
        assert_eq!(
            text.as_deref(),
            Some(r"Hi {person.properties.$name}, \{x\}")
        );
        assert_eq!(liquid("{{ event.event | upcase }}"), None);
        assert_eq!(liquid("{% if x %}"), None);
        assert_eq!(liquid("{{ open"), None);
    }

    #[test]
    fn webhooks_keep_what_they_send() {
        let made = converted(json!({"template_id": "template-webhook", "inputs": {
            "url": {"value": "https://example.test/{event.event}"},
            "headers": {"value": {"Content-Type": "application/json", "X-A": "1"}},
            "body": {"value": {"event": "{event}"}},
            "secret_headers": {"value": {"Authorization": "Bearer {made-up}"}},
        }}))
        .expect("a webhook");
        assert_eq!(made.problem, None);
        assert_eq!(made.template, "webhook");
        assert_eq!(made.inputs["headers"], json!({"X-A": "1"}));
        assert_eq!(
            made.secret["secret_headers"]["Authorization"],
            "Bearer {made-up}"
        );
        let text = converted(json!({"template_id": "template-webhook", "inputs": {
            "url": {"value": "https://example.test"}, "body": {"value": "a={event.event}"},
            "headers": {"value": {"content-type": "text/plain"}},
        }}))
        .expect("a text");
        assert_eq!((text.template, text.problem), ("http", None));
        assert_eq!(text.inputs["content_type"], "text/plain");
    }

    #[test]
    fn what_we_cannot_do_stays_off() {
        let slack = json!({"template_id": "template-slack", "inputs": {"text": {"value": "x"}}});
        assert_eq!(converted(slack).and_then(|made| made.problem), Some(SLACK));
        let teams = |more: Value| {
            let mut row = json!({"template_id": "template-microsoft-teams", "inputs": {
                "webhookUrl": {"value": "https://example.test/a"}, "text": {"value": "x"}}});
            row.as_object_mut()
                .expect("a map")
                .extend(more.as_object().cloned().unwrap_or_default());
            converted(row).expect("teams").problem.is_some()
        };
        assert!(!teams(json!({})));
        assert!(teams(json!({"masking": {"ttl": 60}})));
        assert!(teams(json!({"mappings": [{"name": "a"}]})));
        assert!(teams(json!({"filters": {"source": "person-updates"}})));
        assert!(teams(json!({"filters": {"events": "x"}})));
        assert!(converted(json!({"template_id": "template-hubspot"})).is_none());
        for name in OUR_TEMPLATES {
            assert!(converted(json!({"template_id": name})).is_some(), "{name}");
        }
    }

    #[test]
    fn names_in_findings_are_never_what_somebody_typed() {
        assert_eq!(
            template_of(&old(json!({"template_id": "template-hubspot"}))),
            "template-hubspot"
        );
        assert_eq!(
            template_of(&old(json!({"template_id": "My Secret"}))),
            "own code"
        );
        assert_eq!(template_of(&old(json!({}))), "own code");
    }
}
