//! What ingestion adds to `$ai_…` events, in PostHog's properties, so that queries,
//! insights and copied events all read the same.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::{cost, parse_text};

/// Spans around a call must not have a cost too, or it is counted twice.
const COSTED: [&str; 3] = ["$ai_generation", "$ai_embedding", "$ai_evaluation"];
const IDS: [&str; 5] = [
    "$ai_trace_id",
    "$ai_parent_id",
    "$ai_span_id",
    "$ai_generation_id",
    "$ai_session_id",
];
/// All other properties that are read. The large ones only up to [`MAX_CONTENT`].
const READ: [&str; 47] = [
    "$ai_input_cost_usd",
    "$ai_output_cost_usd",
    "$ai_request_cost_usd",
    "$ai_web_search_cost_usd",
    "$ai_total_cost_usd",
    "$ai_cost_passthrough",
    "$ai_cache_reporting_exclusive",
    "$ai_model",
    "$ai_provider",
    "$ai_framework",
    "$ai_service_tier",
    "$ai_input_token_price",
    "$ai_output_token_price",
    "$ai_cache_read_token_price",
    "$ai_cache_write_token_price",
    "$ai_cache_write_1h_token_price",
    "$ai_request_price",
    "$ai_web_search_price",
    "$ai_input_tokens",
    "$ai_output_tokens",
    "$ai_text_input_tokens",
    "$ai_text_output_tokens",
    "$ai_reasoning_tokens",
    "$ai_cache_read_input_tokens",
    "$ai_cache_creation_input_tokens",
    "$ai_cache_creation_5m_input_tokens",
    "$ai_cache_creation_1h_input_tokens",
    "$ai_audio_input_tokens",
    "$ai_image_input_tokens",
    "$ai_audio_output_tokens",
    "$ai_image_output_tokens",
    "$ai_cache_read_audio_tokens",
    "$ai_cache_read_image_tokens",
    "$ai_request_count",
    "$ai_web_search_count",
    "$ai_usage",
    "$ai_model_parameters",
    "$ai_temperature",
    "$ai_stream",
    "$ai_max_tokens",
    "$ai_is_error",
    "$ai_error",
    "$ai_error_normalized",
    "$ai_tools_called",
    "$ai_tool_call_count",
    "$ai_output_choices",
    "$ai_model_cost_used",
];
const MAX_CONTENT: usize = 500_000;
/// In all of them together. An answer of a model has some hundreds.
const MAX_VALUES: usize = 50_000;

/// Properties to set, as JSON, and those to remove. `get` gives the JSON of a property.
pub fn changes<'a>(
    event: &str,
    get: impl Fn(&str) -> Option<&'a str>,
) -> Vec<(String, Option<String>)> {
    if !event.starts_with("$ai_") {
        return vec![];
    }
    let mut before = Map::new();
    let mut left = MAX_VALUES;
    for key in IDS.into_iter().chain(READ) {
        let json = get(key).filter(|json| json.len() <= MAX_CONTENT);
        let value = json.and_then(|json| parse_text(json, &mut left));
        if let Some(value) = value {
            before.insert(key.to_owned(), value);
        }
    }
    let mut after = before.clone();
    // Of any size, as nobody needs it later.
    let usage = get("$ai_usage").is_some();
    enrich(event, &mut after, left);

    let set = after
        .iter()
        .filter(|(key, value)| before.get(*key) != Some(*value));
    let mut changes: Vec<_> = set
        .map(|(key, value)| (key.clone(), Some(value.to_string())))
        .collect();
    let gone = before.keys().filter(|key| !after.contains_key(*key));
    changes.extend(gone.map(|key| (key.clone(), None)));
    if usage && COSTED.contains(&event) && !before.contains_key("$ai_usage") {
        changes.push(("$ai_usage".into(), None));
    }
    changes
}

fn enrich(event: &str, props: &mut Map<String, Value>, left: usize) {
    for key in IDS {
        let text = match props.get(key) {
            Some(Value::Number(number)) => number.to_string(),
            Some(Value::Bool(value)) => value.to_string(),
            Some(Value::Array(_) | Value::Object(_)) => {
                props.remove(key);
                continue;
            }
            _ => continue,
        };
        props.insert(key.into(), text.into());
    }
    let is_true = |value: &Value| *value == json!(true) || *value == json!("true");
    let has_name = props
        .get("$ai_error_normalized")
        .is_some_and(|name| !name.is_null() && *name != json!(""));
    if props.get("$ai_is_error").is_some_and(is_true) && !has_name {
        let text = match props.get("$ai_error") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => group_error(text),
            Some(other) => group_error(&other.to_string()),
        };
        let text = if text.is_empty() {
            "Unknown error".into()
        } else {
            text
        };
        props.insert("$ai_error_normalized".into(), text.into());
    }
    if !COSTED.contains(&event) {
        return;
    }
    cost::read_usage(props);
    cost::add_costs(props);
    if let Some(Value::Object(from)) = props.get("$ai_model_parameters").cloned() {
        for (key, names) in [
            ("$ai_temperature", &["temperature"][..]),
            ("$ai_stream", &["stream"]),
            ("$ai_max_tokens", &["max_tokens", "max_completion_tokens"]),
        ] {
            if let Some(value) = names.iter().find_map(|name| from.get(*name)) {
                props.insert(key.into(), value.clone());
            }
        }
    }
    if event == "$ai_generation" {
        add_tools(props, left);
    }
}

/// The same error with other ids and numbers gets the same text, as PostHog makes it.
fn group_error(text: &str) -> String {
    static RULES: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
        let rules = [
            (
                r"(?i)req_[a-z0-9]+|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}",
                "<ID>",
            ),
            (
                r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]+Z?",
                "<TIMESTAMP>",
            ),
            (
                r"(?i)projects/[0-9a-z-]+(/[a-z]+/[0-9a-z-]+)+",
                "projects/<PATH>",
            ),
            (
                r#""responseId":"[a-zA-Z0-9_-]+""#,
                r#""responseId":"<RESPONSE_ID>""#,
            ),
            (r#""id":\s*"[a-zA-Z0-9_-]+""#, r#""id": "<ID>""#),
            (
                r#"tool_call_id=['"][a-zA-Z0-9_-]+['"]"#,
                "tool_call_id='<TOOL_CALL_ID>'",
            ),
            (r"toolu_[a-zA-Z0-9]+", "<TOOL_ID>"),
            (
                r"function call call_[a-zA-Z0-9]+",
                "function call call_<CALL_ID>",
            ),
            (r"(user_id.{0,4})user_[a-zA-Z0-9]+", "${1}user_<USER_ID>"),
            (r"0x[0-9a-fA-F]+", "<OBJECT_ID>"),
            (r#"(?i)id=['"][a-z0-9_-]+['"]"#, "id='<ID>'"),
            (r#""tokenCount":\s*[0-9]+"#, r#""tokenCount":<TOKEN_COUNT>"#),
            (r"[0-9]{9,}", "<ID>"),
            (r"[0-9]+", "<N>"),
            (r"\s+", " "),
        ];
        let rules = rules.into_iter();
        rules
            .filter_map(|(rule, name)| Some((Regex::new(rule).ok()?, name)))
            .collect()
    });
    let mut text: Cow<'_, str> = match text.char_indices().nth(1000) {
        Some((end, _)) => format!("{}...", &text[..end]).into(),
        None => text.into(),
    };
    for (rule, name) in RULES.iter() {
        if let Cow::Owned(changed) = rule.replace_all(&text, *name) {
            text = changed.into();
        }
    }
    text.trim().to_owned()
}

const MAX_TOOLS: usize = 100;

/// Names of the tools that the model wants to use, with commas.
fn add_tools(props: &mut Map<String, Value>, mut left: usize) {
    let mut names = vec![];
    match props.get("$ai_tools_called") {
        None | Some(Value::Null) => {
            let parsed;
            let choices = match props.get("$ai_output_choices") {
                Some(Value::String(text)) => {
                    parsed = parse_text(text, &mut left).unwrap_or(Value::Null);
                    &parsed
                }
                Some(other) => other,
                None => return,
            };
            let choices = choices.get("choices").unwrap_or(choices);
            for choice in choices.as_array().into_iter().flatten() {
                read_tools(choice, &mut names);
            }
        }
        Some(Value::Array(sent)) => {
            names.extend(sent.iter().filter_map(Value::as_str).map(str::to_owned))
        }
        Some(Value::String(sent)) => names.extend(sent.split(',').map(str::to_owned)),
        Some(_) => {}
    }
    let clean = |name: String| {
        let name: String = name.trim().replace(',', "_").chars().take(200).collect();
        (!name.is_empty()).then_some(name)
    };
    let names: Vec<_> = names
        .into_iter()
        .filter_map(clean)
        .take(MAX_TOOLS)
        .collect();
    if names.is_empty() {
        props.remove("$ai_tools_called");
        return;
    }
    let count = props.entry("$ai_tool_call_count").or_insert(Value::Null);
    if count.is_null() {
        *count = names.len().into();
    }
    props.insert("$ai_tools_called".into(), names.join(",").into());
}

/// Reads the shapes of OpenAI, Anthropic, Gemini, OpenTelemetry and the Vercel AI SDK.
fn read_tools(choice: &Value, names: &mut Vec<String>) {
    let kind = |item: &Value| item["type"].as_str().unwrap_or_default().to_owned();
    if matches!(
        &*kind(choice),
        "function_call" | "custom_tool_call" | "computer_call"
    ) {
        names.extend(choice["name"].as_str().map(str::to_owned));
        return;
    }
    let message = choice.get("message").filter(|message| message.is_object());
    let message = message.unwrap_or(choice);
    for list in ["tool_calls", "content", "parts"] {
        for call in message[list].as_array().into_iter().flatten() {
            let calls = ["tool_use", "tool-call", "tool_call", "function"];
            let is_call = calls.contains(&&*kind(call));
            let name = call.pointer("/functionCall/name");
            let name = name.or_else(|| call.pointer("/function/name"));
            let name = name.or_else(|| {
                let own = call.get("name").or_else(|| call.get("toolName"));
                own.filter(|_| is_call)
            });
            names.extend(name.and_then(Value::as_str).map(str::to_owned));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The event as it is stored.
    fn stored(event: &str, properties: Value) -> Value {
        let Value::Object(mut properties) = properties else {
            panic!()
        };
        let raw: Map<String, Value> = properties
            .iter()
            .map(|(key, value)| (key.clone(), value.to_string().into()))
            .collect();
        for (key, json) in changes(event, |key| raw.get(key)?.as_str()) {
            match json {
                Some(json) => properties.insert(key, serde_json::from_str(&json).unwrap()),
                None => properties.remove(&key),
            };
        }
        properties.into()
    }

    #[test]
    fn a_generation() {
        let sent = json!({"$ai_model": "gpt-4o-mini", "$ai_trace_id": 7, "$ai_parent_id": {},
            "$ai_input_tokens": 1000, "$ai_output_tokens": 500, "own": [1],
            "$ai_usage": {"x": 1}, "$ai_input": "a",
            "$ai_model_parameters": {"temperature": 0.5, "max_completion_tokens": 9}});
        let event = stored("$ai_generation", sent.clone());
        assert_eq!(event["$ai_total_cost_usd"], 0.00045);
        assert_eq!(event["$ai_model_cost_used"], "openai/gpt-4o-mini");
        assert_eq!(
            (&event["$ai_trace_id"], &event["own"]),
            (&json!("7"), &json!([1]))
        );
        assert_eq!(
            (&event["$ai_temperature"], &event["$ai_max_tokens"]),
            (&json!(0.5), &json!(9))
        );
        assert!(event.get("$ai_usage").is_none() && event.get("$ai_parent_id").is_none());
        // Spans have no cost, and other events stay as they are.
        assert!(
            stored("$ai_span", sent.clone())
                .get("$ai_total_cost_usd")
                .is_none()
        );
        assert_eq!(stored("$pageview", sent.clone()), sent);
        // Again, as for an event that a mirror sends on: the cost stays.
        let again = stored("$ai_generation", event);
        assert_eq!(again["$ai_total_cost_usd"], 0.00045);
    }

    #[test]
    fn many_small_values_are_not_read() {
        let mut choices = vec![json!({"type": "function_call", "name": "a"})];
        let event = json!({"$ai_output_choices": choices, "$ai_input_tokens": 5});
        assert_eq!(stored("$ai_generation", event)["$ai_tools_called"], "a");
        choices.extend(vec![json!([0]); MAX_VALUES]);
        let choices = Value::from(choices);
        for choices in [choices.to_string().into(), choices] {
            let event = json!({"$ai_output_choices": choices, "$ai_input_tokens": 5,
                "$ai_output_tokens": 1, "$ai_model": "gpt-4o-mini"});
            let event = stored("$ai_generation", event);
            assert_eq!(event.get("$ai_tools_called"), None);
            assert_eq!(
                event["$ai_output_choices"], choices,
                "it stays as it was sent"
            );
            assert!(event["$ai_total_cost_usd"].is_number());
        }
    }

    #[test]
    fn errors_are_grouped() {
        let name = |error: Value| {
            let sent = json!({"$ai_is_error": true, "$ai_error": error});
            stored("$ai_span", sent)["$ai_error_normalized"].clone()
        };
        assert_eq!(
            name(json!("Limit 500 of req_abc123  hit")),
            "Limit <N> of <ID> hit"
        );
        assert_eq!(name(json!({"message": "a"})), r#"{"message":"a"}"#);
        assert_eq!(name(Value::Null), "Unknown error");
        assert!(
            stored("$ai_span", json!({"$ai_error": "a"}))
                .get("$ai_error_normalized")
                .is_none()
        );
    }

    #[test]
    fn tools() {
        let names = |choices: Value| {
            let event = stored("$ai_generation", json!({"$ai_output_choices": choices}));
            event["$ai_tools_called"].clone()
        };
        let openai = json!([{"role": "assistant", "tool_calls": [
            {"type": "function", "function": {"name": "a"}}, {"function": {"name": "b,c"}}]}]);
        assert_eq!(names(openai.clone()), "a,b_c");
        assert_eq!(names(openai.to_string().into()), "a,b_c", "as text");
        let anthropic = json!([{"content": [{"type": "text", "name": "no"},
            {"type": "tool_use", "name": "a"}]}]);
        assert_eq!(names(anthropic), "a");
        assert_eq!(names(json!([{"type": "function_call", "name": "a"}])), "a");
        assert_eq!(
            names(json!([{"role": "assistant", "content": "a"}])),
            Value::Null
        );
        assert_eq!(names(json!("tool_use")), Value::Null);
        let sent = stored("$ai_generation", json!({"$ai_tools_called": ["a", "b"]}));
        assert_eq!(
            (&sent["$ai_tools_called"], &sent["$ai_tool_call_count"]),
            (&json!("a,b"), &json!(2))
        );
    }
}
