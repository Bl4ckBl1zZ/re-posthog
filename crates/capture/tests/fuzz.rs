//! Any JSON gets an answer, and what is accepted is stored in a readable form.

#![allow(clippy::unwrap_used, reason = "tests may panic")]

mod common;

use std::sync::Arc;

use app_capture::Settings;
use common::{TOKEN, TestLog, events, post, post_v1, replays, send, text};
use proptest::prelude::*;
use serde_json::{Value, json};

/// Values that sometimes have the right type.
fn value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<f64>().prop_map(Value::from),
        ".{0,12}".prop_map(Value::from),
        prop::sample::select(vec![
            "2025-07-01T11:00:00Z",
            "2025-07-01T11:00:00+02",
            "-9999-12-31",
            "1751371140",
            "$performance_event",
            "0197c5a0-0000-7000-8000-000000000001",
            "undefined",
            TOKEN,
        ])
        .prop_map(Value::from),
    ];
    leaf.prop_recursive(3, 24, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::from),
            prop::collection::btree_map(key(), inner, 0..8)
                .prop_map(|map| Value::Object(map.into_iter().collect())),
        ]
    })
}

fn key() -> impl Strategy<Value = String> {
    let known = [
        "event",
        "distinct_id",
        "token",
        "uuid",
        "properties",
        "timestamp",
        "offset",
        "$set",
        "$set_once",
        "batch",
        "sent_at",
        "historical_migration",
        "options",
        "session_id",
        "created_at",
        "$session_id",
        "$window_id",
        "$snapshot_data",
        "$heatmap_data",
        "$cookieless_mode",
        "$lib",
        "process_person_profile",
    ];
    let known: Vec<String> = known.iter().map(|key| (*key).to_owned()).collect();
    prop_oneof![9 => prop::sample::select(known), 1 => ".{0,8}"]
}

/// `base` with some fields replaced by `other`.
fn mixed(mut base: Value, other: Value) -> Value {
    if let (Some(base), Value::Object(other)) = (base.as_object_mut(), other) {
        base.extend(other);
    }
    base
}

proptest! {
    #[test]
    fn any_json(root in value(), properties in value(), cut in 0..400_usize) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let log = Arc::new(TestLog::default());
            let server = common::router(&common::context(log.clone(), 0), Settings::default());
            let properties = mixed(
                json!({"$session_id": "s", "$snapshot_data": [], "distinct_id": "d"}),
                properties,
            );
            let event = json!({
                "event": "a", "distinct_id": "d", "token": TOKEN, "properties": properties,
                "uuid": "0197c5a0-0000-7000-8000-000000000001", "timestamp": "2025-07-01T11:00:00Z",
            });
            let event = mixed(event, root.clone());
            let batch = json!({
                "created_at": "2025-07-01T11:00:00Z", "token": TOKEN, "batch": [event.clone()],
            });
            for (path, body) in [
                ("/e", root.to_string()),
                ("/engage", event.to_string()),
                ("/batch", batch.to_string()),
                ("/s", event.to_string()),
                ("/s", root.to_string()),
            ] {
                let (status, body) = text(send(&server, post(path, body)).await).await;
                assert!([200, 400, 401].contains(&status.as_u16()), "{path} {status} {body}");
            }
            let mut body = batch.to_string().into_bytes();
            let (status, answer) = text(send(&server, post_v1(body.clone())).await).await;
            if status == 200 {
                let answer: Value = serde_json::from_str(&answer).unwrap();
                assert_eq!(answer["results"].as_object().unwrap().len(), 1);
            }
            body.truncate(body.len().saturating_sub(cut));
            send(&server, post("/e", body.clone())).await;
            send(&server, post_v1(body)).await;

            for event in events(&*log).await {
                assert!(event.distinct_id.chars().count() <= 200);
                assert!(!event.distinct_id.contains('\0') && !event.event.is_empty());
                assert!(event.properties.get().starts_with('{'));
                serde_json::from_str::<Value>(event.properties.get()).unwrap();
            }
            for replay in replays(&*log).await {
                assert!(replay.items.get().starts_with('['));
            }
        });
    }
}
