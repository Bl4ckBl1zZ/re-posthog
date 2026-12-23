//! What a generation cost, from its tokens. Fills in PostHog's properties, and never
//! overwrites a cost that the client has sent.

use serde_json::{Map, Value, json};

use crate::prices::{self, Rates};

type Props = Map<String, Value>;

/// Numbers, also as text. Python SDKs send `Decimal` that way.
pub fn number(props: &Props, key: &str) -> Option<f64> {
    match props.get(key)? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => {
            let text = text.trim();
            let plain = |c: char| c.is_ascii_digit() || "+-.eE".contains(c);
            text.chars().all(plain).then(|| text.parse().ok()).flatten()
        }
        _ => None,
    }
    .filter(|number| number.is_finite())
}

fn tokens(props: &Props, key: &str) -> f64 {
    number(props, key).unwrap_or(0.0)
}

fn text<'a>(props: &'a Props, key: &str) -> Option<&'a str> {
    props.get(key)?.as_str()
}

/// Without the last digits, which only show how computers add: 0.1 + 0.2.
fn rounded(value: f64) -> f64 {
    format!("{value:.12e}").parse().unwrap_or(value)
}

const PARTS: [&str; 4] = [
    "$ai_input_cost_usd",
    "$ai_output_cost_usd",
    "$ai_request_cost_usd",
    "$ai_web_search_cost_usd",
];
const TOTAL: &str = "$ai_total_cost_usd";

const INPUT_COUNTS: [&str; 7] = [
    "$ai_input_tokens",
    "$ai_cache_read_input_tokens",
    "$ai_cache_creation_input_tokens",
    "$ai_cache_creation_5m_input_tokens",
    "$ai_cache_creation_1h_input_tokens",
    "$ai_audio_input_tokens",
    "$ai_image_input_tokens",
];
const OUTPUT_COUNTS: [&str; 5] = [
    "$ai_output_tokens",
    "$ai_text_output_tokens",
    "$ai_reasoning_tokens",
    "$ai_audio_output_tokens",
    "$ai_image_output_tokens",
];

pub fn add_costs(props: &mut Props) {
    for key in PARTS.into_iter().chain([TOTAL]) {
        if props.contains_key(key) {
            match number(props, key) {
                Some(cost) => props.insert(key.into(), json!(cost)),
                None => props.remove(key),
            };
        }
    }
    let sent = |key| number(props, key).is_some_and(|cost| cost != 0.0);
    if sent(PARTS[0]) && sent(PARTS[1]) {
        if !sent(TOTAL) {
            props.insert(TOTAL.into(), json!(sum(props)));
        }
        props.insert("$ai_cost_model_source".into(), "passthrough".into());
        return;
    }
    let keeps = matches!(props.get("$ai_cost_passthrough"),
        Some(value) if *value == json!(true) || *value == json!("true"));
    if keeps && props.contains_key(TOTAL) {
        props.insert("$ai_cost_model_source".into(), "passthrough".into());
        return;
    }

    let own = (
        number(props, "$ai_input_token_price"),
        number(props, "$ai_output_token_price"),
    );
    if let (Some(input), Some(output)) = own {
        let rates = Rates {
            input,
            output,
            cache_read: number(props, "$ai_cache_read_token_price"),
            cache_write: number(props, "$ai_cache_write_token_price"),
            cache_write_1h: number(props, "$ai_cache_write_1h_token_price")
                .or_else(|| number(props, "$ai_cache_write_token_price")),
            request: number(props, "$ai_request_price"),
            web_search: number(props, "$ai_web_search_price"),
            ..Rates::default()
        };
        apply(props, &rates, false);
        note(props, "custom", "custom", "custom");
        return;
    }

    let Some(model) = text(props, "$ai_model") else {
        return;
    };
    let lower = model.to_lowercase();
    // It has another price for long inputs, and no field for that in the table.
    let large = lower.contains("gemini-2.5-pro-preview")
        && !lower.ends_with("-tts")
        && tokens(props, "$ai_input_tokens") > 200_000.0;
    let model = if large {
        "gemini-2.5-pro-preview:large"
    } else {
        model
    };
    let (provider, tier) = (text(props, "$ai_provider"), text(props, "$ai_service_tier"));
    let Some(price) = prices::find(model, provider, tier) else {
        return;
    };
    apply(props, price.rates, price.model.contains("gemini-"));
    let source = if price.is_own { "manual" } else { "openrouter" };
    note(props, price.model, source, &price.provider);
}

fn note(props: &mut Props, model: &str, source: &str, provider: &str) {
    props.insert("$ai_model_cost_used".into(), model.into());
    props.insert("$ai_cost_model_source".into(), source.into());
    props.insert("$ai_cost_model_provider".into(), provider.into());
}

fn sum(props: &Props) -> f64 {
    rounded(PARTS.iter().map(|key| tokens(props, key)).sum())
}

fn is_anthropic(props: &Props) -> bool {
    let is = |text: &str| text.eq_ignore_ascii_case("anthropic");
    let model = text(props, "$ai_model").unwrap_or_default().to_lowercase();
    text(props, "$ai_provider").is_some_and(is)
        || model.contains("anthropic")
        || model.starts_with("claude")
}

/// Whether the input tokens do not include those from the cache.
fn excludes_cache(props: &Props) -> bool {
    if let Some(Value::Bool(told)) = props.get("$ai_cache_reporting_exclusive") {
        return *told;
    }
    let is =
        |key, name: &str| text(props, key).is_some_and(|value| value.eq_ignore_ascii_case(name));
    let through_gateway = is("$ai_provider", "gateway") && is("$ai_framework", "vercel");
    if is_anthropic(props) && !through_gateway {
        return true;
    }
    let cached = tokens(props, "$ai_cache_read_input_tokens")
        + tokens(props, "$ai_cache_creation_input_tokens");
    tokens(props, "$ai_input_tokens") < cached
}

/// Tokens written to a cache for 5 minutes and for an hour.
fn cache_writes(props: &Props) -> (f64, f64) {
    let short = number(props, "$ai_cache_creation_5m_input_tokens");
    let long = number(props, "$ai_cache_creation_1h_input_tokens");
    match (short, long) {
        (Some(short), Some(long)) => (short, long),
        _ => (tokens(props, "$ai_cache_creation_input_tokens"), 0.0),
    }
}

fn apply(props: &mut Props, rates: &Rates, is_gemini: bool) {
    let has = |keys: &[&str]| keys.iter().any(|key| number(props, key).is_some());
    let (has_input, has_output) = (has(&INPUT_COUNTS), has(&OUTPUT_COUNTS));
    let requests = number(props, "$ai_request_count").unwrap_or(1.0);
    let request = rates.request.unwrap_or(0.0) * requests;
    let searches = tokens(props, "$ai_web_search_count");
    let search = rates.web_search.unwrap_or(0.0) * searches;
    let has_cost = PARTS
        .iter()
        .chain([&TOTAL])
        .any(|key| props.contains_key(*key));
    if !has_input && !has_output && !has_cost && request <= 0.0 && search <= 0.0 {
        // Nothing is known. Zero would look like a free one.
        return;
    }

    let exclusive = excludes_cache(props);
    let (short, long) = cache_writes(props);
    let mut context = tokens(props, "$ai_input_tokens");
    if exclusive {
        context += tokens(props, "$ai_cache_read_input_tokens") + short + long;
    }
    let mut rates = rates.clone();
    if rates
        .long_from
        .is_some_and(|from| from > 0.0 && context > from)
    {
        rates.input = rates.long_input.unwrap_or(rates.input);
        rates.output = rates.long_output.unwrap_or(rates.output);
        rates.cache_read = rates.long_cache_read.or(rates.cache_read);
        rates.cache_write = rates.long_cache_write.or(rates.cache_write);
        rates.cache_write_1h = None;
    }

    let mut set = |key: &str, cost: f64| {
        if !props.contains_key(key) {
            props.insert(key.into(), json!(rounded(cost)));
        }
    };
    if has_output {
        set(PARTS[1], 0.0);
    }
    set(PARTS[2], request);
    set(PARTS[3], search);
    // The two that need the other properties; `set` has them borrowed.
    let sent_output = has_output && props[PARTS[1]] != json!(0.0);
    if has_output && !sent_output {
        let cost = output_cost(props, &rates);
        props.insert(PARTS[1].into(), json!(rounded(cost)));
    }
    if has_input {
        props.insert("$ai_cache_reporting_exclusive".into(), exclusive.into());
        if !props.contains_key(PARTS[0]) {
            let cost = input_cost(props, &rates, exclusive, is_gemini);
            props.insert(PARTS[0].into(), json!(rounded(cost)));
        }
    }
    if !props.contains_key(TOTAL) {
        props.insert(TOTAL.into(), json!(sum(props)));
    }
}

fn input_cost(props: &Props, rates: &Rates, exclusive: bool, is_gemini: bool) -> f64 {
    let get = |key| tokens(props, key);
    let read = get("$ai_cache_read_input_tokens");
    let (audio, image) = (get("$ai_audio_input_tokens"), get("$ai_image_input_tokens"));
    let limit = |value: f64, most: f64| value.min(most).max(0.0);
    let read_audio = limit(get("$ai_cache_read_audio_tokens"), audio.min(read));
    let read_image = limit(
        get("$ai_cache_read_image_tokens"),
        image.min(read - read_audio),
    );
    let read_text = read - read_audio - read_image;

    let anthropic = is_anthropic(props);
    let share = if anthropic { 0.1 } else { 0.5 };
    let read_rate = rates.cache_read.unwrap_or(rates.input * share);
    let mut cost = (audio - read_audio) * rates.audio.unwrap_or(rates.input)
        + (image - read_image) * rates.image.unwrap_or(rates.input)
        + read_audio
            * rates
                .audio_cache
                .or(rates.cache_read)
                .unwrap_or(rates.input * 0.5)
        + read_image * rates.image_cache.unwrap_or(read_rate)
        + read_text * read_rate;

    let (short, long) = cache_writes(props);
    let written = if anthropic {
        cost += short * rates.cache_write.unwrap_or(rates.input * 1.25)
            + long * rates.cache_write_1h.unwrap_or(rates.input * 2.0);
        short + long
    } else {
        let written = get("$ai_cache_creation_input_tokens");
        cost += written * rates.cache_write.unwrap_or(rates.input);
        // Gemini takes the usual rate for them, and by the hour for keeping them.
        if is_gemini {
            cost += written * (rates.input - rates.cache_write.unwrap_or(rates.input));
        }
        written
    };
    let mut plain = get("$ai_input_tokens") - audio - image;
    if exclusive {
        plain += read_image;
    } else {
        plain -= read_text + written;
    }
    if audio > 0.0 || image > 0.0 {
        plain = plain.max(0.0);
    }
    cost + plain * rates.input
}

/// These models do not count what they think as output.
pub fn thinks_apart(model: &str) -> bool {
    let lower = model.to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let Some(rest) = name.strip_prefix("gemini-") else {
        return false;
    };
    let version = rest.split('-').next().unwrap_or_default();
    rest.contains('-') && (version == "2.5" || version == "3" || version.starts_with("3."))
}

fn output_cost(props: &Props, rates: &Rates) -> f64 {
    let get = |key| tokens(props, key);
    let audio = get("$ai_audio_output_tokens");
    let image = get("$ai_image_output_tokens");
    let explicit = props.get("$ai_text_output_tokens").filter(|v| !v.is_null());
    let mut plain = match explicit {
        Some(_) => get("$ai_text_output_tokens"),
        None if audio > 0.0 || image > 0.0 => (get("$ai_output_tokens") - audio - image).max(0.0),
        None => get("$ai_output_tokens"),
    };
    if text(props, "$ai_model").is_some_and(thinks_apart) {
        plain += get("$ai_reasoning_tokens");
    }
    plain * rates.output
        + audio * rates.audio_output.unwrap_or(rates.output)
        + image * rates.image_output.unwrap_or(rates.output)
}

/// Counts by kind and time to live from `$ai_usage`, the provider's own answer, which is
/// not kept.
pub fn read_usage(props: &mut Props) {
    let Some(usage) = props.remove("$ai_usage") else {
        return;
    };
    let mut places = vec![&usage];
    for path in [
        "/usage/raw",
        "/rawResponse/usageMetadata",
        "/providerMetadata/google",
        "/providerMetadata/anthropic/usage",
        "/rawUsage/providerMetadata/google",
        "/rawUsage/usage/raw",
        "/rawUsage/rawResponse/usageMetadata",
    ] {
        places.extend(usage.pointer(path));
    }
    let mut found = vec![];
    for place in places {
        for (names, side) in [
            (
                &[
                    "promptTokensDetails",
                    "prompt_tokens_details",
                    "input_tokens_by_modality",
                ][..],
                "input",
            ),
            (
                &[
                    "candidatesTokensDetails",
                    "candidates_tokens_details",
                    "outputTokenDetails",
                    "output_tokens_by_modality",
                ],
                "output",
            ),
            (
                &[
                    "cacheTokensDetails",
                    "cache_tokens_details",
                    "cached_tokens_by_modality",
                ],
                "cache_read",
            ),
        ] {
            let details = names.iter().find_map(|name| place.get(name));
            for (kind, count) in details.into_iter().flat_map(kinds) {
                let key = match (side, &*kind) {
                    ("cache_read", "audio" | "image") => format!("$ai_cache_read_{kind}_tokens"),
                    ("input" | "output", "audio" | "image") => format!("$ai_{kind}_{side}_tokens"),
                    ("input" | "output", "text") => format!("$ai_text_{side}_tokens"),
                    _ => continue,
                };
                if count > 0 || kind == "text" {
                    found.push((key, json!(count)));
                }
            }
        }
        let audio = place.pointer("/prompt_tokens_details/cached_tokens_details/audio_tokens");
        if let Some(count) = audio.and_then(Value::as_u64).filter(|count| *count > 0) {
            found.push(("$ai_cache_read_audio_tokens".into(), json!(count)));
        }
        for time in ["5m", "1h"] {
            let count = place.pointer(&format!("/cache_creation/ephemeral_{time}_input_tokens"));
            if let Some(count) = count.filter(|count| count.as_f64().is_some_and(|n| n >= 0.0)) {
                found.push((
                    format!("$ai_cache_creation_{time}_input_tokens"),
                    count.clone(),
                ));
            }
        }
    }
    props.extend(found);
}

/// `[{modality: "AUDIO", tokenCount: 5}]`, `{audioTokens: 5}` or `{audio_tokens: 5}`.
fn kinds(details: &Value) -> Vec<(String, u64)> {
    match details {
        Value::Array(items) => {
            let read = |item: &Value| {
                let kind = item.get("modality")?.as_str()?.to_lowercase();
                let names = ["tokenCount", "token_count", "tokens"];
                let count = names.iter().find_map(|name| item.get(name)?.as_u64());
                Some((kind, count?))
            };
            items.iter().filter_map(read).collect()
        }
        Value::Object(fields) => {
            let read = |(name, count): (&String, &Value)| {
                let kind = name.strip_suffix("Tokens").or_else(|| {
                    let kind = name.strip_suffix("_tokens")?;
                    (kind == "audio").then_some(kind)
                })?;
                Some((kind.to_owned(), count.as_u64()?))
            };
            fields.iter().filter_map(read).collect()
        }
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn costs(value: Value) -> (Option<f64>, Option<f64>, Option<f64>) {
        let Value::Object(mut props) = value else {
            panic!()
        };
        read_usage(&mut props);
        add_costs(&mut props);
        let get = |key| number(&props, key);
        (get(PARTS[0]), get(PARTS[1]), get(TOTAL))
    }

    fn own(more: Value) -> Value {
        let mut value = json!({"$ai_input_token_price": 0.001, "$ai_output_token_price": 0.01});
        let map = value.as_object_mut().unwrap();
        map.extend(more.as_object().unwrap().clone());
        value
    }

    #[test]
    fn tokens_times_price() {
        let found = costs(json!({"$ai_model": "gpt-4o-mini", "$ai_provider": "openai",
            "$ai_input_tokens": 1000, "$ai_output_tokens": 500}));
        assert_eq!(found, (Some(0.00015), Some(0.0003), Some(0.00045)));
        let text = costs(json!({"$ai_model": "gpt-4o-mini", "$ai_input_tokens": "1000"}));
        assert_eq!(
            text,
            (Some(0.00015), None, Some(0.00015)),
            "a number as text"
        );
    }

    #[test]
    fn what_is_not_known_has_no_cost() {
        let none = (None, None, None);
        assert_eq!(costs(json!({"$ai_input_tokens": 5})), none);
        let unknown = json!({"$ai_model": "nobodys-own", "$ai_input_tokens": 5});
        assert_eq!(costs(unknown), none);
        assert_eq!(
            costs(json!({"$ai_model": "gpt-4o-mini"})),
            none,
            "no tokens"
        );
        assert_eq!(costs(json!({"$ai_model": 7, "$ai_input_tokens": 5})), none);
    }

    #[test]
    fn costs_of_the_client_stay() {
        let both = json!({"$ai_model": "gpt-4o-mini", "$ai_input_tokens": 9,
            "$ai_input_cost_usd": 1.0, "$ai_output_cost_usd": "2.5"});
        assert_eq!(costs(both), (Some(1.0), Some(2.5), Some(3.5)));
        let total = json!({"$ai_model": "gpt-4o-mini", "$ai_input_tokens": 1000,
            "$ai_total_cost_usd": 7});
        assert_eq!(costs(total), (Some(0.00015), None, Some(7.0)));
        let kept = json!({"$ai_cost_passthrough": true, "$ai_total_cost_usd": 7,
            "$ai_model": "gpt-4o-mini", "$ai_input_tokens": 1000});
        assert_eq!(costs(kept), (None, None, Some(7.0)));
        let wrong = json!({"$ai_model": "gpt-4o-mini", "$ai_input_tokens": 1000,
            "$ai_total_cost_usd": "free"});
        assert_eq!(costs(wrong).2, Some(0.00015));
    }

    #[test]
    fn caches() {
        // OpenAI counts cached tokens as input, Anthropic does not.
        let counts = json!({"$ai_input_tokens": 100, "$ai_cache_read_input_tokens": 60});
        assert_eq!(costs(own(counts)).0, Some(0.07));
        let counts = json!({"$ai_input_tokens": 100, "$ai_cache_read_input_tokens": 60,
            "$ai_cache_creation_input_tokens": 10, "$ai_provider": "anthropic"});
        assert_eq!(costs(own(counts)).0, Some(0.1185));
        let hour = json!({"$ai_input_tokens": 100, "$ai_provider": "anthropic",
            "$ai_usage": {"cache_creation": {"ephemeral_5m_input_tokens": 10,
                "ephemeral_1h_input_tokens": 10}}});
        assert_eq!(costs(own(hour)).0, Some(0.1325));
        // Fewer than cached: they cannot be included.
        let counts = json!({"$ai_input_tokens": 10, "$ai_cache_read_input_tokens": 60});
        assert_eq!(costs(own(counts)).0, Some(0.04));
    }

    #[test]
    fn thinking_and_kinds() {
        assert!(thinks_apart("google/gemini-2.5-flash") && thinks_apart("gemini-3.1-pro"));
        assert!(!thinks_apart("gemini-2.0-flash") && !thinks_apart("gpt-5"));
        let thought = json!({"$ai_model": "gemini-2.5-pro", "$ai_output_tokens": 10,
            "$ai_reasoning_tokens": 5});
        assert_eq!(costs(own(thought)).1, Some(0.15));
        let mut props = json!({"$ai_usage": {"promptTokensDetails": [
            {"modality": "AUDIO", "tokenCount": 7}, {"modality": "TEXT", "tokenCount": 0}, 5]}});
        let props = props.as_object_mut().unwrap();
        read_usage(props);
        assert_eq!(
            json!(props),
            json!({"$ai_audio_input_tokens": 7, "$ai_text_input_tokens": 0})
        );
    }
}
