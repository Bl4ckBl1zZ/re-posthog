use app_core::blob::BlobStore;
use app_core::error::ApiError;
use app_core::event::CapturedReplay;
use app_core::ids::TeamId;
use app_core::log::{DurableLog, Stream};
use app_core::teams::{Team, TeamDirectory};
use async_trait::async_trait;
use proptest::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::metrics::metrics;

const DAY: i64 = 24 * 3600 * 1000;

#[tokio::test]
async fn an_upload_becomes_a_recording() {
    let s = setup().await;
    let (session, start) = (new_session(), now() - 60_000);
    let first = upload(
        &s.team,
        &session,
        &json!([
            meta(start, "https://a.example/x?y=1"),
            click(start + 1000),
            console(start + 1500, "error", "Broken")
        ]),
    );
    let mut second = upload(&s.team, &session, &json!([click(start + 3000)]));
    second.window_id = "window-2".into();
    second.distinct_id = "user-2".into();
    s.store(&[first.clone(), second.clone()]).await;

    let recording = s.get(&format!("/{session}")).await;
    let expected = json!({"id": session, "distinct_id": "user-2", "person_id": null, "person_name": null,
        "recording_duration": 3.0, "active_seconds": 2.0, "inactive_seconds": 1.0,
        "start_url": "https://a.example/x?y=1", "click_count": 2, "keypress_count": 0,
        "mouse_activity_count": 2, "console_log_count": 0, "console_warn_count": 0,
        "console_error_count": 1, "event_count": 4, "block_count": 2,
        "snapshot_source": "web", "ongoing": true});
    for (name, value) in expected.as_object().unwrap() {
        assert_eq!(&recording[name], value, "{name}");
    }
    let start_time: DateTime<Utc> = recording["start_time"].as_str().unwrap().parse().unwrap();
    assert_eq!(start_time, time(start));
    let expires: DateTime<Utc> = recording["expires_at"].as_str().unwrap().parse().unwrap();
    assert_eq!(expires.timestamp(), (start + 3000 + 30 * DAY) / 1000);

    let mut all = [lines(&first), lines(&second)].concat();
    all.sort_unstable();
    assert_eq!(s.played(&session).await, all);
    // Both uploads share a file, and the log row is there.
    assert_eq!((s.log_count().await, s.files().await.len()), (1, 1));
    assert_eq!(metrics(&s.context).await.unwrap().lag_records, 0);
}

#[tokio::test]
async fn what_is_not_stored() {
    // The setting is empty until someone changes it.
    let s = setup_with(|team| team.settings = json!({"capture_console_log_opt_in": null})).await;
    let mut disabled = testing::new_team(&s.context).await;
    disabled.replay_enabled = false;
    let mut context = s.context.clone();
    let teams = vec![Arc::new(s.team.clone()), Arc::new(disabled.clone())];
    context.teams = Arc::new(FakeTeams(teams));
    let s = Setup { context, ..s };

    let items = json!([click(now())]);
    let off = upload(&disabled, "off", &items);
    let mut unknown = upload(&s.team, "unknown", &items);
    unknown.token = "phc_nobody".into();
    let empty = upload(&s.team, "empty", &json!([]));
    let old = upload(
        &s.team,
        "old",
        &json!([click(now() - 7 * DAY - 1000), click(now())]),
    );
    let recent = upload(&s.team, "recent", &json!([click(now() - 7 * DAY + 60_000)]));
    let logs = upload(&s.team, "logs", &json!([console(now(), "error", "x")]));
    s.store(&[off, unknown, empty, old, recent, logs]).await;

    let stored: Vec<_> = s
        .rows()
        .await
        .into_iter()
        .map(|row| row.session_id)
        .collect();
    assert_eq!(stored, ["logs", "recent"]);
    assert!(super::rows(&s.context, &disabled).await.is_empty());
    assert_eq!(s.log_count().await, 0);
    assert_eq!(s.get("/logs").await["console_error_count"], 0);
}

#[tokio::test]
async fn waiting_in_the_log_loses_nothing() {
    let s = setup().await;
    let received = now() - 20 * DAY;
    let mut late = upload(&s.team, "late", &json!([click(received - 1000)]));
    late.received_at = time(received);
    s.store(&[late]).await;
    assert_eq!(s.rows().await.len(), 1);
}

#[tokio::test]
async fn the_same_upload_twice_counts_once() {
    let s = setup().await;
    let first = upload(&s.team, "s", &json!([click(now()), click(now())]));
    let mut again = first.clone();
    again.received_at += chrono::TimeDelta::seconds(3);
    s.store(&[first.clone(), first.clone()]).await;
    s.store(&[again]).await;
    let recording = s.get("/s").await;
    assert_eq!(
        (&recording["event_count"], &recording["block_count"]),
        (&json!(2), &json!(1))
    );
    assert_eq!(s.played("s").await, lines(&first));
    let blocks = s.get("/s/blocks").await;
    assert_eq!(blocks["results"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn deleted_recordings_stay_deleted() {
    let s = setup().await;
    let gone = upload(
        &s.team,
        "gone",
        &json!([click(now()), console(now(), "log", "secret")]),
    );
    let kept = upload(&s.team, "kept", &json!([click(now())]));
    s.store(&[gone.clone(), kept]).await;
    assert_eq!(
        s.call(Method::DELETE, "/gone", None).await.status,
        StatusCode::NO_CONTENT
    );
    // At once, although no job has run.
    assert_eq!(s.listed("").await, ["kept"]);
    for path in ["/gone", "/gone/blocks", "/gone/snapshots"] {
        assert_eq!(
            s.call(Method::GET, path, None).await.status,
            StatusCode::NOT_FOUND
        );
    }
    let late = upload(&s.team, "gone", &json!([click(now())]));
    // Another team has its own sessions, also with the same id.
    let namesake = upload(&s.other, "gone", &json!([click(now())]));
    s.store(&[late, gone, namesake]).await;
    let stored: Vec<_> = s
        .rows()
        .await
        .into_iter()
        .map(|row| row.session_id)
        .collect();
    assert_eq!((stored, s.log_count().await), (vec!["kept".to_owned()], 0));
    assert_eq!(super::rows(&s.context, &s.other).await.len(), 1);
}

#[tokio::test]
async fn lost_and_unreadable_records_do_not_block() {
    let s = setup().await;
    let good = upload(&s.team, "good", &json!([click(now())]));
    s.append(std::slice::from_ref(&good)).await;
    let bad = Bytes::from("\u{1}{not json");
    let future = Bytes::from("\u{9}later version");
    let records = vec![bad.clone(), future];
    s.log.append(Stream::Replay, records).await.unwrap();
    let mut second = good;
    second.uuid = Uuid::now_v7();
    s.append(&[second.clone(), second]).await;
    s.log.lose(Stream::Replay, 0);
    let before = metrics(&s.context).await;
    assert!(before.is_err(), "the consumer is not registered yet");
    s.drain().await;
    assert_eq!(s.rows().await.len(), 1);
    // Kept for people to look at.
    let kept = s.blobs.list("replay-unreadable/", "", 10).await.unwrap();
    assert_eq!(kept.len(), 2);
    assert_eq!(
        s.blobs.get(&kept[0], 0..bad.len() as u64).await.unwrap(),
        bad
    );
    let metrics = metrics(&s.context).await.unwrap();
    assert!(metrics.lost_records >= 1 && metrics.unreadable_records >= 2);
}

struct ShakyTeams(FakeTeams, AtomicU32);

#[async_trait]
impl TeamDirectory for ShakyTeams {
    async fn by_token(&self, token: &str) -> Result<Option<Arc<Team>>, ApiError> {
        if self.1.fetch_add(1, Ordering::Relaxed) < 3 {
            return Err(ApiError::Unavailable("not now".into()));
        }
        self.0.by_token(token).await
    }

    async fn by_id(&self, id: TeamId) -> Result<Option<Arc<Team>>, ApiError> {
        self.0.by_id(id).await
    }
}

#[tokio::test]
async fn a_failed_team_lookup_drops_nothing() {
    let mut s = setup().await;
    let teams = FakeTeams(vec![Arc::new(s.team.clone())]);
    s.context.teams = Arc::new(ShakyTeams(teams, AtomicU32::new(0)));
    s.store(&[upload(&s.team, "s", &json!([click(now())]))])
        .await;
    assert_eq!(s.rows().await.len(), 1);
}

#[tokio::test]
async fn small_batches_and_one_large_record() {
    let s = setup().await;
    let large = "x".repeat(3 << 20);
    let mut uploads: Vec<_> = (0..20)
        .map(|n| upload(&s.team, "s", &json!([click(now() + n)])))
        .collect();
    uploads.insert(
        7,
        upload(
            &s.team,
            "s",
            &json!([{"type": 2, "timestamp": now(), "data": large}]),
        ),
    );
    s.append(&uploads).await;
    drain(
        &s.context,
        Settings {
            batch_bytes: 1000,
            ..FAST
        },
    )
    .await;
    let mut all: Vec<_> = uploads.iter().flat_map(lines).collect();
    all.sort_unstable();
    assert_eq!(s.played("s").await, all);
}

/// Records from `fixtures/sdk/http/s`, as capture makes them.
pub fn fixtures(team: &Team) -> Vec<(String, CapturedReplay)> {
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/sdk/http/s");
    let mut paths: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    let mut uploads = vec![];
    for path in paths {
        let fixture: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for event in fixture["expected_events"].as_array().unwrap() {
            let event = &event["event"];
            let properties = &event["data"]["properties"];
            let text = |value: &Value| value.as_str().unwrap().to_owned();
            let time = |value: &Value| value.as_str().map(|time| time.parse().unwrap());
            let upload = CapturedReplay {
                token: team.api_token.clone(),
                uuid: text(&event["uuid"]).parse().unwrap(),
                distinct_id: text(&event["distinct_id"]),
                session_id: text(&properties["$session_id"]),
                window_id: text(&properties["$window_id"]),
                received_at: time(&event["now"]).unwrap(),
                sent_at: time(&event["sent_at"]),
                snapshot_source: text(&properties["$snapshot_source"]),
                library: text(&properties["$lib"]),
                host: None,
                items: serde_json::value::to_raw_value(&properties["$snapshot_items"]).unwrap(),
            };
            uploads.push((
                path.file_stem().unwrap().to_str().unwrap().to_owned(),
                upload,
            ));
        }
    }
    uploads
}

#[tokio::test]
async fn fixtures_of_the_sdks_come_back_unchanged() {
    // They are old, and the expiry job of another test must not take them.
    let s = setup_with(|team| team.replay_retention_days = 10_000).await;
    let fixtures = fixtures(&s.team);
    assert!(fixtures.len() >= 15);
    for (name, mut upload) in fixtures {
        // Many share a session and a uuid.
        upload.session_id = name.clone();
        s.store(std::slice::from_ref(&upload)).await;
        let mut expected = lines(&upload);
        expected.sort_unstable();
        assert_eq!(s.played(&name).await, expected, "{name}");
    }
    let recording = s.get("/web-old-2").await;
    assert_eq!(recording["click_count"], 2);
    let recording = s.get("/web-replay-1").await;
    assert!(
        recording["start_url"]
            .as_str()
            .unwrap()
            .contains("/web-replay?utm_source=fixture")
    );
    assert_eq!(s.get("/source-mobile").await["snapshot_source"], "mobile");
}

fn odd_text() -> impl Strategy<Value = String> {
    prop_oneof![
        ".*",
        // One character for each byte, as the SDK packs data.
        prop::collection::vec(any::<u8>(), 0..300)
            .prop_map(|bytes| bytes.into_iter().map(char::from).collect()),
        Just("\u{85}\u{2028}\n\r\t\"\\/\0".to_owned()),
    ]
}

/// JSON as text, with things that a JSON library would change.
fn odd_event() -> impl Strategy<Value = String> {
    let value = prop_oneof![
        odd_text().prop_map(|text| json!(text).to_string()),
        Just(r#""\ud83d\u0000\u00e9\/""#.to_owned()),
        Just("1e400".to_owned()),
        Just("12345678901234567890.10".to_owned()),
        Just("{ \"a\" : [ ] , \"a\" : { } }".to_owned()),
        Just("[".repeat(300) + &"]".repeat(300)),
    ];
    let key = odd_text().prop_map(|text| json!(text).to_string());
    let extra = prop::collection::vec((key, value.clone()), 0..4);
    (0..7, value, extra, -DAY..DAY).prop_map(|(kind, data, extra, time)| {
        let time = now() + time;
        let mut event = format!("{{\"type\":{kind},\"data\":{data}");
        for (key, value) in extra {
            event.push_str(&format!(", {key}:{value}"));
        }
        format!("{event},\"timestamp\":{time}}}")
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 12, max_shrink_iters: 60, ..ProptestConfig::default() })]

    /// Many uploads in each case, since a case needs the databases.
    #[test]
    fn everything_comes_back_unchanged(
        uploads in prop::collection::vec((0..4, odd_text(), prop::collection::vec(odd_event(), 1..8)), 1..40),
    ) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let s = setup().await;
            let mut expected: Vec<Vec<String>> = vec![vec![]; 4];
            let mut records = vec![];
            for (session, window, events) in &uploads {
                let items = format!("[{}]", events.join(","));
                let mut upload = raw_upload(&s.team, &format!("s{session}"), &items);
                upload.window_id.clone_from(window);
                let window = json!(window);
                expected[*session as usize].extend(events.iter().map(|e| format!("[{window},{e}]")));
                records.push(upload);
            }
            s.store(&records).await;
            for (session, mut expected) in expected.into_iter().enumerate() {
                expected.sort_unstable();
                assert_eq!(s.played(&format!("s{session}")).await, expected);
            }
        });
    }
}

/// Any of these would stop everything after it, or fill the memory.
#[tokio::test]
async fn harmful_ids_are_dropped() {
    let s = setup().await;
    let good = upload(&s.team, "good", &json!([click(now())]));
    let with = |change: fn(&mut CapturedReplay)| {
        let mut upload = upload(&s.team, "bad", &json!([click(now())]));
        change(&mut upload);
        upload
    };
    let uploads = [
        with(|upload| upload.session_id = "a\0".into()),
        with(|upload| upload.session_id = String::new()),
        with(|upload| upload.session_id = "a".repeat(71)),
        with(|upload| upload.window_id = "w".repeat(1025)),
        with(|upload| upload.token.push('\0')),
        with(|upload| {
            upload.session_id = "a".repeat(70);
            upload.window_id = "w".repeat(1024);
        }),
        good,
    ];
    s.store(&uploads).await;
    let stored: Vec<_> = s
        .rows()
        .await
        .into_iter()
        .map(|row| row.session_id)
        .collect();
    assert_eq!(stored, ["a".repeat(70), "good".into()]);
    let metrics = metrics(&s.context).await.unwrap();
    assert_eq!(
        (metrics.dropped_wrong_id, metrics.dropped_unknown_token),
        (4, 1)
    );
}

/// Uploads share files, however steadily they arrive.
#[tokio::test]
async fn steady_traffic_makes_few_files() {
    let s = setup().await;
    let settings = Settings {
        wait: Duration::from_millis(400),
        ..FAST
    };
    let begin = std::time::Instant::now();
    let mut sent = 0;
    let send = async {
        while begin.elapsed() < Duration::from_secs(2) {
            s.append(&[upload(&s.team, "s", &json!([click(now())]))])
                .await;
            sent += 1;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::select! {
        () = send => {}
        () = consumer::run(&s.context, settings) => {}
    }
    drain(&s.context, settings).await;
    let (files, rows) = (s.files().await.len(), s.rows().await.len());
    println!("{rows} uploads in {files} files");
    assert_eq!(rows, sent);
    // One each 400 ms, and one that was interrupted and written again.
    assert!((1..=7).contains(&files), "{files}");
}

/// What did not fit into a batch does not wait again.
#[tokio::test]
async fn a_backlog_does_not_wait() {
    let s = setup().await;
    let uploads: Vec<_> = (0..10)
        .map(|n| upload(&s.team, "s", &json!([click(now() + n)])))
        .collect();
    s.append(&uploads).await;
    let settings = Settings {
        batch_bytes: 1000,
        wait: Duration::from_secs(1),
        ..FAST
    };
    let begin = std::time::Instant::now();
    drain(&s.context, settings).await;
    assert!(s.files().await.len() >= 4);
    assert!(begin.elapsed() < Duration::from_secs(3));
}
