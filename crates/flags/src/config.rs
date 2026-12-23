//! The configuration that SDKs load, made from the settings of a team.

use app_core::teams::Team;
use axum::http::HeaderMap;
use reqwest::Url;
use serde_json::{Map, Value, json};

/// The answer of `/array/<token>/config`, for the page that asks.
pub fn build(
    team: &Team,
    has_flags: bool,
    suppressed: &[Value],
    headers: &HeaderMap,
) -> Map<String, Value> {
    let on = |name: &str| is_on(&team.settings[name]);
    let console_logs = team.settings["logs_settings"].get("capture_console_logs");
    let performance = match on("capture_performance_opt_in") || on("autocapture_web_vitals_opt_in")
    {
        true => json!({
            "network_timing": on("capture_performance_opt_in"),
            "web_vitals": on("autocapture_web_vitals_opt_in"),
            "web_vitals_allowed_metrics": team.settings["autocapture_web_vitals_allowed_metrics"],
        }),
        false => json!(false),
    };
    let config = json!({
        "supportedCompression": ["gzip", "gzip-js"],
        "hasFeatureFlags": has_flags,
        "captureDeadClicks": on("capture_dead_clicks"),
        "capturePerformance": performance,
        "autocapture_opt_out": on("autocapture_opt_out"),
        "autocaptureExceptions": on("autocapture_exceptions_opt_in"),
        "analytics": {"endpoint": "/i/v0/e/"},
        "elementsChainAsString": true,
        "errorTracking": {
            "autocaptureExceptions": on("autocapture_exceptions_opt_in"),
            "suppressionRules": suppressed,
        },
        "logs": {"captureConsoleLogs": console_logs.is_some_and(is_on)},
        "sessionRecording": session_recording(team, headers),
        // They are not stored, so browsers need not send them.
        "heatmaps": false,
        "conversations": false,
        "surveys": false,
        "productTours": false,
        // Without it, posthog-js up to 1.207.1 makes a person for every visitor.
        "defaultIdentifiedOnly": true,
        "siteApps": [],
    });
    match config {
        Value::Object(config) => config,
        _ => Map::new(),
    }
}

/// What Python calls true.
fn is_on(value: &Value) -> bool {
    !crate::is_falsy(value)
}

/// The value, or null for an empty one.
fn or_null(value: &Value) -> &Value {
    if is_on(value) { value } else { &Value::Null }
}

/// An SDK that gets `false` stops, one that gets nothing records on.
fn session_recording(team: &Team, headers: &HeaderMap) -> Value {
    let setting = |name: &str| &team.settings[format!("session_recording_{name}")];
    let domains = team.settings["recording_domains"].as_array();
    let domains: Vec<&str> = domains
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !team.replay_enabled || !(domains.is_empty() || is_permitted(&domains, headers)) {
        return json!(false);
    }
    let script = or_null(&team.settings["extra_settings"]["recorder_script"]);
    let script = is_on(script).then(|| json!({"script": script}));
    let canvas = is_on(&team.settings["session_replay_config"]["record_canvas"]);
    let linked_flag = setting("linked_flag");
    let linked_flag = linked_flag.is_object().then(|| flag_for_sdk(linked_flag));
    let mut config = json!({
        "endpoint": "/s/",
        "version": 1,
        "consoleLogRecordingEnabled": is_on(&team.settings["capture_console_log_opt_in"]),
        // For posthog-js up to 1.115.0.
        "recorderVersion": "v2",
        "minimumDurationMilliseconds": or_null(setting("minimum_duration_milliseconds")),
        "networkPayloadCapture": or_null(setting("network_payload_capture_config")),
        "masking": or_null(setting("masking_config")),
        "urlBlocklist": setting("url_blocklist_config"),
        "scriptConfig": script,
        "recordCanvas": canvas,
        "canvasFps": canvas.then_some(3),
        "canvasQuality": canvas.then_some("0.4"),
        "sampleRate": sample_rate(setting("sample_rate")),
        "linkedFlag": linked_flag.flatten(),
        "urlTriggers": setting("url_trigger_config"),
        "eventTriggers": setting("event_trigger_config"),
        "triggerMatchType": setting("trigger_match_type_config"),
    });
    let stored = setting("trigger_groups");
    if is_on(stored) {
        let empty = vec![];
        let groups = match (stored, stored.get("groups")) {
            (Value::Object(_), None) => Some(&empty),
            (_, groups) => groups.and_then(Value::as_array),
        };
        let readable: Vec<Value> = groups
            .into_iter()
            .flatten()
            .filter_map(trigger_group)
            .collect();
        if readable.is_empty() && groups.is_none_or(|groups| !groups.is_empty()) {
            // Without a group the SDK would use the empty old triggers, and those
            // record every session.
            return json!(false);
        }
        config["version"] = json!(2);
        config["triggerGroups"] = readable.into();
    }
    config
}

/// A decimal without trailing zeros. All sessions are null.
fn sample_rate(stored: &Value) -> Option<String> {
    let rate = match stored {
        Value::String(rate) => rate.clone(),
        Value::Number(rate) => rate.to_string(),
        _ => return None,
    };
    let rate = match rate.contains('.') {
        true => rate.trim_end_matches('0').trim_end_matches('.'),
        false => &rate,
    };
    (rate != "1").then(|| rate.to_owned())
}

fn flag_for_sdk(linked: &Value) -> Option<Value> {
    let key = linked.get("key").filter(|key| !key.is_null())?;
    Some(
        match linked.get("variant").filter(|variant| is_on(variant)) {
            Some(variant) => json!({"flag": key, "variant": variant}),
            None => key.clone(),
        },
    )
}

/// None for a group on which the SDK would throw.
fn trigger_group(group: &Value) -> Option<Value> {
    let mut group = group.clone();
    let conditions = group.get_mut("conditions")?.as_object_mut()?;
    match conditions.get_mut("events") {
        Some(Value::Array(events)) => {
            for event in events.iter_mut().filter(|event| event.is_string()) {
                *event = json!({"name": event.take()});
            }
        }
        None | Some(Value::Null) => {}
        Some(_) => return None,
    }
    if let Some(flag) = conditions.get_mut("flag")
        && flag["key"].as_str().is_some_and(|key| !key.is_empty())
        && let Some(converted) = flag_for_sdk(flag)
    {
        *flag = converted;
    }
    Some(group)
}

const MOBILE: [&str; 5] = [
    "posthog-android",
    "posthog-ios",
    "posthog-react-native",
    "posthog-flutter",
    "posthog-unity",
];

fn is_permitted(domains: &[&str], headers: &HeaderMap) -> bool {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let agent = header("user-agent").unwrap_or_default();
    if MOBILE.iter().any(|name| agent.contains(name)) {
        return true;
    }
    let hosts = [header("origin"), header("referer")].into_iter().flatten();
    let hosts: Vec<String> = hosts.filter_map(host).collect();
    let domains: Vec<String> = domains.iter().filter_map(|domain| host(domain)).collect();
    hosts
        .iter()
        .any(|host| domains.iter().any(|domain| host_matches(domain, host)))
}

/// The host of a URL, in which `*` is allowed.
fn host(url: &str) -> Option<String> {
    let url = Url::parse(&url.replace('*', "_wildcard_")).ok()?;
    Some(url.host_str()?.replace("_wildcard_", "*"))
}

fn host_matches(domain: &str, host: &str) -> bool {
    let without_www = |host: &'_ str| host.strip_prefix("www.").unwrap_or(host).to_owned();
    if !domain.contains('*') {
        return without_www(domain) == without_www(host);
    }
    matches_wildcard(domain, host) || matches_wildcard(domain, &without_www(host))
}

/// `*` stands for any text. Each part is found as early as possible.
fn matches_wildcard(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let last = parts.next_back().unwrap_or_default();
    let Some(mut rest) = text
        .strip_prefix(first)
        .and_then(|rest| rest.strip_suffix(last))
    else {
        return false;
    };
    for part in parts {
        match rest.find(part) {
            Some(start) => rest = &rest[start + part.len()..],
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::testing;

    fn recording(settings: Value, headers: &[(&'static str, &str)]) -> Value {
        let headers = headers.iter().map(|(name, value)| {
            (
                axum::http::HeaderName::from_static(name),
                value.parse().unwrap(),
            )
        });
        let team = Team {
            settings,
            replay_enabled: true,
            ..testing::team(1)
        };
        build(&team, true, &[], &headers.collect())["sessionRecording"].clone()
    }

    #[test]
    fn the_settings_of_a_new_team() {
        let team = Team {
            replay_enabled: false,
            ..testing::team(1)
        };
        let config = build(&team, true, &[], &HeaderMap::new());
        let fixture = include_str!("../../../fixtures/sdk/project.json");
        let fixture: Value = serde_json::from_str(fixture).unwrap();
        assert_eq!(Value::Object(config), fixture["config"]);
    }

    #[test]
    fn recording_settings() {
        let config = recording(
            json!({
                "session_recording_sample_rate": "0.50",
                "session_recording_minimum_duration_milliseconds": 0,
                "session_recording_linked_flag": {"id": 1, "key": "a", "variant": "b"},
                "session_recording_masking_config": {"maskAllInputs": true},
                "session_replay_config": {"record_canvas": true},
                "capture_console_log_opt_in": true,
            }),
            &[],
        );
        assert_eq!(
            config,
            json!({
                "endpoint": "/s/", "recorderVersion": "v2", "version": 1,
                "consoleLogRecordingEnabled": true, "sampleRate": "0.5",
                "minimumDurationMilliseconds": null,
                "linkedFlag": {"flag": "a", "variant": "b"}, "networkPayloadCapture": null,
                "masking": {"maskAllInputs": true}, "urlTriggers": null, "urlBlocklist": null,
                "eventTriggers": null, "triggerMatchType": null, "scriptConfig": null,
                "recordCanvas": true, "canvasFps": 3, "canvasQuality": "0.4",
            })
        );
        let rate = |rate: Value| {
            recording(json!({"session_recording_sample_rate": rate}), &[])["sampleRate"].clone()
        };
        assert_eq!(rate(json!("1.00")), Value::Null);
        assert_eq!(rate(json!(1)), Value::Null);
        assert_eq!(rate(json!("0.00")), json!("0"));
        assert_eq!(rate(json!(0.25)), json!("0.25"));
    }

    #[test]
    fn trigger_groups() {
        let groups = |groups: Value| {
            let settings = json!({"session_recording_trigger_groups": groups});
            recording(settings, &[])
        };
        let good = json!({"id": "g", "sampleRate": 0.5, "conditions": {
            "events": ["buy", {"name": "x"}], "flag": {"id": 3, "key": "k"}}});
        let config = groups(json!({"version": 2, "groups": [good, {"conditions": 5}]}));
        assert_eq!(config["version"], 2);
        let expected = json!([{"id": "g", "sampleRate": 0.5, "conditions": {
            "events": [{"name": "buy"}, {"name": "x"}], "flag": "k"}}]);
        assert_eq!(config["triggerGroups"], expected);
        assert_eq!(
            groups(json!({"version": 2, "groups": [{"conditions": 5}]})),
            json!(false)
        );
        assert_eq!(groups(json!([1])), json!(false));
        assert_eq!(
            groups(json!({"version": 2, "groups": []}))["triggerGroups"],
            json!([])
        );
    }

    #[test]
    fn recording_domains() {
        let allowed = |domain: &str, name: &'static str, value: &str| {
            recording(json!({"recording_domains": [domain]}), &[(name, value)]) != json!(false)
        };
        assert!(allowed(
            "https://example.com",
            "origin",
            "https://www.example.com"
        ));
        assert!(allowed(
            "https://*.example.com",
            "referer",
            "https://a.b.example.com/x"
        ));
        assert!(!allowed(
            "https://*.example.com",
            "origin",
            "https://example.com"
        ));
        assert!(!allowed(
            "https://example.com",
            "origin",
            "https://example.com.evil.net"
        ));
        assert!(allowed(
            "https://app-*.example.com",
            "origin",
            "https://app-1.example.com"
        ));
        assert!(!allowed("https://example.com", "user-agent", "curl/8"));
        assert!(allowed(
            "https://example.com",
            "user-agent",
            "posthog-ios/3.0"
        ));
    }
}
