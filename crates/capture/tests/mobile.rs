//! What the SDKs for phones send. See `tests/fixtures/mobile`.

#![allow(clippy::unwrap_used, reason = "tests may panic")]

mod common;

use std::io::Write as _;
use std::sync::Arc;

use app_capture::Settings;
use common::{TestLog, post, replays, send};
use serde_json::Value;

const FILES: [&str; 2] = [
    include_str!("../../../tests/fixtures/mobile/android.json"),
    include_str!("../../../tests/fixtures/mobile/ios.json"),
];

#[tokio::test]
async fn recordings_of_phones_are_stored_whole() {
    let requests: Vec<Value> = FILES
        .iter()
        .flat_map(|file| serde_json::from_str::<Vec<Value>>(file).unwrap())
        .collect();
    let mut names = Vec::new();
    for request in &requests {
        let log = Arc::new(TestLog::default());
        let server = common::router(&common::context(log.clone(), 0), Settings::default());
        let mut body = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        body.write_all(request["body"].to_string().as_bytes())
            .unwrap();
        let text = |name: &str| request[name].as_str().unwrap().to_owned();
        let mut upload = post(&text("path"), body.finish().unwrap());
        for (header, name) in [
            ("user-agent", "user_agent"),
            ("content-type", "content_type"),
            ("content-encoding", "content_encoding"),
        ] {
            let value = text(name).parse().unwrap();
            upload.headers_mut().insert(header, value);
        }
        assert_eq!(send(&server, upload).await.status(), 200);

        let stored = replays(&*log).await;
        let [replay] = &stored[..] else {
            panic!("{} records", stored.len())
        };
        assert_eq!(replay.token, "phc_mobilefixture");
        assert_eq!(replay.distinct_id, "ann");
        assert_eq!(replay.snapshot_source, "mobile");
        // They do not send a window.
        assert_eq!(replay.window_id, replay.session_id);
        let events = request["body"].as_array().unwrap();
        // One of them sends an item without a list around it.
        let items = events
            .iter()
            .flat_map(|event| match &event["properties"]["$snapshot_data"] {
                Value::Array(items) => items.clone(),
                item => vec![item.clone()],
            });
        let kept: Vec<Value> = serde_json::from_str(replay.items.get()).unwrap();
        assert_eq!(kept, items.collect::<Vec<_>>());
        names.push(replay.library.clone());
    }
    assert_eq!(names, ["posthog-android", "posthog-flutter", "posthog-ios"]);
}
