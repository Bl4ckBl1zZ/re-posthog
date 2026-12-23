//! The events and recordings of the generator.

use chrono::{DateTime, SecondsFormat, Utc};
use uuid::Uuid;

use crate::{Rng, mix, session_id};

const USERS: u64 = 2000;

#[derive(Debug, Clone)]
pub struct Sender {
    pub run: String,
    pub token: String,
    pub seed: u64,
}

/// The time in a UUIDv7.
pub fn time_of(uuid: Uuid) -> DateTime<Utc> {
    let ms = (uuid.as_u128() >> 80) as i64;
    DateTime::from_timestamp_millis(ms).unwrap_or_default()
}

pub fn iso(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Bodies are written by hand: this is the generator's main cost.
///
/// All of an event follows from its number, uuid and way, so the checker can make it
/// again and compare it with what is stored.
pub fn event_json(sender: &Sender, browser: bool, number: u64, uuid: Uuid) -> String {
    let rng = &mut Rng::new(sender.seed ^ mix(number ^ 0x00e7_e247));
    let now = time_of(uuid);
    let mark = format!(
        r#""lt_run":"{}","lt_seq":{number},"lt_uuid":"{uuid}""#,
        sender.run
    );
    let user = rng.below(USERS);
    let timestamp = iso(now);
    if !browser {
        let (event, more) = match rng.below(20) {
            0 => {
                let plan = format!("plan-{}", rng.below(4));
                (
                    "subscription changed",
                    format!(r#""$set":{{"plan":"{plan}"}},"new_plan":"{plan}","#),
                )
            }
            1..=9 => ("api request", String::new()),
            _ => ("order completed", String::new()),
        };
        return format!(
            r#"{{"event":"{event}","uuid":"{uuid}","distinct_id":"lt-user-{user}","timestamp":"{timestamp}","options":{{"process_person_profile":true}},"properties":{{{more}{mark},"amount":{},"currency":"EUR","path":"/v1/orders/{}","duration_ms":{},"region":"eu-{}","$lib":"posthog-node","$lib_version":"6.13.3","$is_server":true,"$geoip_disable":true}}}}"#,
            rng.below(100_000) as f64 / 100.0,
            rng.below(1_000_000),
            rng.below(900),
            rng.below(3),
        );
    }
    let page = rng.below(200);
    let (event, more) = match rng.below(20) {
        0..=7 => ("$pageview", r#""title":"Synthetic page","#.to_owned()),
        8..=14 => (
            "$autocapture",
            format!(
                r#""$event_type":"click","$ce_version":1,"$elements_chain":"span.label:text=\"Open\"nth-child=\"1\"nth-of-type=\"1\";button.btn.btn-primary:attr__class=\"btn btn-primary\"attr__data-id=\"{page}\"nth-child=\"3\"nth-of-type=\"2\";div.toolbar:nth-child=\"1\"nth-of-type=\"1\";main:nth-child=\"2\"nth-of-type=\"1\";body:nth-child=\"2\"nth-of-type=\"1\"","#
            ),
        ),
        15..=17 => (
            "$pageleave",
            format!(
                r#""$prev_pageview_pathname":"/p/{page}","$prev_pageview_duration":{},"$prev_pageview_max_scroll_percentage":0.8,"#,
                rng.below(300)
            ),
        ),
        _ => (
            "item added",
            format!(r#""sku":"sku-{page}","quantity":{},"#, rng.between(1, 5)),
        ),
    };
    // Most visitors are anonymous, as with `identified_only`.
    let known = rng.below(5) == 0;
    let distinct_id = if known {
        format!("lt-user-{user}")
    } else {
        format!("0197c5a0-{:04x}-7000-8000-{user:012x}", user & 0xffff)
    };
    format!(
        r#"{{"uuid":"{uuid}","event":"{event}","properties":{{{more}{mark},"token":"{token}","distinct_id":"{distinct_id}","$process_person_profile":{known},"$is_identified":{known},"$device_id":"0197c5a0-{user:04x}-7000-8000-00000000d0d0","$session_id":"0197c5a0-{user:04x}-7000-8000-0000000055e5","$window_id":"0197c5a0-{user:04x}-7000-8000-000000003333","$os":"Windows","$os_version":"10.0","$browser":"Chrome","$browser_version":143,"$browser_language":"en-GB","$browser_language_prefix":"en","$device_type":"Desktop","$raw_user_agent":"Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36","$current_url":"https://app.example.test/p/{page}?tab=overview","$host":"app.example.test","$pathname":"/p/{page}","$screen_height":1440,"$screen_width":2560,"$viewport_height":1271,"$viewport_width":2560,"$referrer":"https://www.example.test/","$referring_domain":"www.example.test","utm_source":null,"utm_medium":null,"utm_campaign":null,"gclid":null,"$lib":"web","$lib_version":"1.467.5","$insert_id":"{number:016x}","$time":{seconds}.{millis:03},"$active_feature_flags":["lt-half"],"$feature/lt-half":true,"$configured_session_timeout_ms":1800000,"$sdk_debug_retry_queue_size":0,"$lib_custom_api_host":"https://events.example.test"}},"timestamp":"{timestamp}"}}"#,
        token = sender.token,
        seconds = now.timestamp(),
        millis = now.timestamp_subsec_millis(),
    )
}

/// About 40 KB that compresses like a page.
pub fn snapshot_text(seed: u64) -> String {
    let rng = &mut Rng::new(seed ^ 0x51a9);
    let mut nodes = String::new();
    for id in 2..500 {
        let words = [rng.below(5000), rng.below(5000)];
        nodes.push_str(&format!(
            r#"{{"type":2,"tagName":"div","attributes":{{"class":"row-{}"}},"childNodes":[{{"type":3,"textContent":"text {} {}","id":{}}}],"id":{id}}},"#,
            rng.below(40), words[0], words[1], id + 1000
        ));
    }
    nodes.pop();
    nodes
}

pub fn replay_json(sender: &Sender, session: u64, uuid: Uuid, nodes: &str) -> String {
    let now = time_of(uuid);
    let ms = now.timestamp_millis();
    format!(
        r#"[{{"event":"$snapshot","uuid":"{uuid}","timestamp":"{at}","sent_at":"{at}","properties":{{"token":"{token}","distinct_id":"lt-user-{session}","$session_id":"{id}","$window_id":"{id}","$lib":"web","$snapshot_bytes":{size},"$snapshot_data":[{{"type":4,"timestamp":{ms},"data":{{"href":"https://app.example.test/","width":2560,"height":1271}}}},{{"type":5,"timestamp":{ms},"data":{{"tag":"lt_upload","payload":{{"uuid":"{uuid}"}}}}}},{{"type":2,"timestamp":{ms},"data":{{"node":{{"type":0,"childNodes":[{nodes}],"id":1}},"initialOffset":{{"left":0,"top":0}}}}}}]}}}}]"#,
        at = iso(now),
        token = sender.token,
        id = session_id(sender.seed, session),
        size = nodes.len(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::event_uuid;

    #[test]
    fn bodies_are_json_with_the_mark_and_repeatable() {
        let sender = Sender {
            run: "r".into(),
            token: "phc_t".into(),
            seed: 3,
        };
        for number in 0..500 {
            let uuid = event_uuid(1, number, 1_700_000_000_123);
            assert_eq!(time_of(uuid).timestamp_millis(), 1_700_000_000_123);
            let text = event_json(&sender, number % 2 == 0, number, uuid);
            assert_eq!(text, event_json(&sender, number % 2 == 0, number, uuid));
            let event: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(event["properties"]["lt_seq"], number);
            assert_eq!(event["properties"]["lt_uuid"], uuid.to_string());
        }
        let nodes = snapshot_text(3);
        let replay = replay_json(&sender, 1, Uuid::nil(), &nodes);
        let replay: Value = serde_json::from_str(&replay).unwrap();
        assert!(replay[0]["properties"]["$snapshot_data"].is_array());
    }
}
