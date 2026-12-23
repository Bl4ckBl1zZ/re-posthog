//! What ingestion adds to `$ai_…` events, in PostHog's properties, so that queries,
//! insights and copied events all read the same.

use serde_json::Value;

use crate::cost::{self, Price, Usage};

const COSTED: [&str; 3] = ["$ai_generation", "$ai_embedding", "$ai_evaluation"];
const IDS: [&str; 5] = [
    "$ai_trace_id",
    "$ai_parent_id",
    "$ai_span_id",
    "$ai_generation_id",
    "$ai_session_id",
];

/// Properties to set, as JSON. `get` gives the JSON of a property of the event.
pub fn additions<'a>(
    event: &str,
    get: impl Fn(&str) -> Option<&'a str>,
) -> Vec<(&'static str, String)> {
    let mut added = vec![];
    if !event.starts_with("$ai_") {
        return added;
    }
    // Ids are compared as text.
    for key in IDS {
        match get(key).and_then(|json| json.bytes().next()) {
            None | Some(b'"' | b'n') => {}
            Some(b'{' | b'[') => added.push((key, "null".into())),
            Some(_) => added.push((key, format!("\"{}\"", get(key).unwrap_or_default().trim()))),
        }
    }
    if COSTED.contains(&event) {
        add_cost(&mut added, &get);
        add_parameters(&mut added, &get);
    }
    added
}

fn add_cost<'a>(
    added: &mut Vec<(&'static str, String)>,
    get: &impl Fn(&str) -> Option<&'a str>,
) {
    let number = |key: &str| {
        let value: Value = serde_json::from_str(get(key)?).ok()?;
        let number = match &value {
            Value::String(text) if !text.trim().is_empty() => text.trim().parse().ok(),
            other => other.as_f64(),
        };
        number.filter(|number: &f64| number.is_finite())
    };
    let text = |key: &str| serde_json::from_str::<String>(get(key)?).ok();
    let mut set = |key: &'static str, value: Value| added.push((key, value.to_string()));

    let parts = [
        "$ai_input_cost_usd",
        "$ai_output_cost_usd",
        "$ai_request_cost_usd",
        "$ai_web_search_cost_usd",
    ];
    let sent = parts.map(number);
    let sent_total = number("$ai_total_cost_usd");
    let positive = |cost: Option<f64>| cost.is_some_and(|cost| cost > 0.0);
    if positive(sent[0]) && positive(sent[1]) {
        if !positive(sent_total) {
            let total = sent.iter().flatten().sum();
            set("$ai_total_cost_usd", cost::rounded(total).into());
        }
        return set("$ai_cost_model_source", "passthrough".into());
    }
    let passes = matches!(get("$ai_cost_passthrough"), Some("true" | "\"true\""));
    if passes && sent_total.is_some() {
        return set("$ai_cost_model_source", "passthrough".into());
    }

    let model = text("$ai_model").unwrap_or_default();
    let own = number("$ai_input_token_price").zip(number("$ai_output_token_price"));
    let own = own.map(|(input, output)| Price {
        input,
        output,
        cache_read: number("$ai_cache_read_token_price"),
        cache_write: number("$ai_cache_write_token_price"),
        cache_write_1h: number("$ai_cache_write_1h_token_price"),
        request: number("$ai_request_price"),
        web_search: number("$ai_web_search_price"),
    });
    let (name, source, price) = match &own {
        Some(price) => ("custom", "custom", price),
        None if model.is_empty() => return,
        None => match cost::price(&model) {
            Some((name, price)) => (name, "openrouter", price),
            None => return,
        },
    };
    let usage = Usage {
        input: number("$ai_input_tokens"),
        output: number("$ai_output_tokens"),
        cache_read: number("$ai_cache_read_input_tokens"),
        cache_write: number("$ai_cache_creation_input_tokens"),
        cache_write_5m: number("$ai_cache_creation_5m_input_tokens"),
        cache_write_1h: number("$ai_cache_creation_1h_input_tokens"),
        reasoning: number("$ai_reasoning_tokens"),
        web_searches: number("$ai_web_search_count"),
        exclusive: match get("$ai_cache_reporting_exclusive") {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        },
    };
    set("$ai_model_cost_used", name.into());
    set("$ai_cost_model_source", source.into());
    let provider = text("$ai_provider").unwrap_or_default();
    let Some(cost) = cost::cost(&model, &provider, price, &usage) else {
        return;
    };
    let ours = [
        cost.input,
        cost.output,
        Some(cost.request),
        Some(cost.web_search),
    ];
    let mut total = 0.0;
    for ((key, sent), ours) in parts.into_iter().zip(sent).zip(ours) {
        total += sent.or(ours).unwrap_or(0.0);
        if let (None, Some(ours)) = (sent, ours) {
            set(key, ours.into());
        }
    }
    if sent_total.is_none() {
        set("$ai_total_cost_usd", cost::rounded(total).into());
    }
}

fn add_parameters<'a>(
    added: &mut Vec<(&'static str, String)>,
    get: &impl Fn(&str) -> Option<&'a str>,
) {
    let parameters = get("$ai_model_parameters").and_then(|json| serde_json::from_str(json).ok());
    let Some(Value::Object(parameters)) = parameters else {
        return;
    };
    for (key, from) in [
        ("$ai_temperature", &["temperature"][..]),
        ("$ai_stream", &["stream"]),
        ("$ai_max_tokens", &["max_tokens", "max_completion_tokens"]),
    ] {
        if let Some(value) = from.iter().find_map(|name| parameters.get(*name)) {
            added.push((key, value.to_string()));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;

    fn enriched(event: &str, properties: Value) -> BTreeMap<String, Value> {
        let raw: BTreeMap<String, String> = properties
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.to_string()))
            .collect();
        additions(event, |key| raw.get(key).map(String::as_str))
            .into_iter()
            .map(|(key, json)| (key.to_owned(), serde_json::from_str(&json).unwrap()))
            .collect()
    }

    #[test]
    fn a_generation_gets_its_cost() {
        let properties = json!({"$ai_model": "gpt-4o-mini", "$ai_provider": "openai", "$ai_trace_id": 7,
            "$ai_input_tokens": 1000, "$ai_output_tokens": "2000",
            "$ai_model_parameters": {"temperature": 0.5, "max_completion_tokens": 9}});
        let added = enriched("$ai_generation", properties.clone());
        let (_, price) = cost::price("gpt-4o-mini").unwrap();
        let total = cost::rounded(price.input * 1000.0 + price.output * 2000.0);
        assert_eq!(added["$ai_total_cost_usd"], json!(total));
        assert_eq!(added["$ai_model_cost_used"], "openai/gpt-4o-mini");
        assert_eq!(added["$ai_trace_id"], "7");
        assert_eq!(added["$ai_temperature"], 0.5);
        assert_eq!(added["$ai_max_tokens"], 9);
        // A span costs nothing by itself, and other events are left alone.
        assert!(!enriched("$ai_span", properties.clone()).contains_key("$ai_total_cost_usd"));
        assert!(enriched("$pageview", properties).is_empty());
    }

    #[test]
    fn costs_and_prices_of_the_sender_win() {
        let sent = json!({"$ai_model": "gpt-4o", "$ai_input_cost_usd": 0.1, "$ai_output_cost_usd": 0.2});
        let added = enriched("$ai_generation", sent);
        assert_eq!(added["$ai_total_cost_usd"], 0.3);
        assert_eq!(added["$ai_cost_model_source"], "passthrough");
        let sent = json!({"$ai_model": "mine", "$ai_input_tokens": 10, "$ai_output_tokens": 1,
            "$ai_input_token_price": 0.5, "$ai_output_token_price": 1});
        let added = enriched("$ai_generation", sent);
        assert_eq!(added["$ai_total_cost_usd"], 6.0);
        assert_eq!(added["$ai_cost_model_source"], "custom");
    }

    #[test]
    fn unknown_models_have_no_cost() {
        let sent = json!({"$ai_model": "zzz", "$ai_input_tokens": 10, "$ai_output_tokens": 1});
        assert!(enriched("$ai_generation", sent).is_empty());
    }
}
