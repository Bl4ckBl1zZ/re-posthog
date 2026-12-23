use std::collections::BTreeMap;

use super::*;
use crate::import::{
    ConsoleLog, Figures, ImportError, ImportReport, OldBlock, import, split_windows,
};

fn old_block(team: &Team, session: &str, text: String) -> OldBlock {
    OldBlock {
        team_id: team.id,
        session_id: session.into(),
        block_id: Uuid::new_v4(),
        window_id: "w".into(),
        distinct_id: "old-user".into(),
        first_timestamp: time(1_600_000_000_000),
        last_timestamp: time(1_600_000_005_000),
        figures: Figures {
            event_count: 1,
            active_milliseconds: 1500,
            ..Figures::default()
        },
        first_url: "https://old.example/".into(),
        snapshot_source: "web".into(),
        expires_at: Utc::now() + chrono::TimeDelta::days(9),
        lines: text.into(),
        console_logs: vec![],
    }
}

const LINE: &str = "[\"w\", {\"timestamp\":1,\"x\":\"\\u0000\\ud83d\u{85}\"}]\n";

fn report(written: usize, existing: usize, deleted: usize) -> ImportReport {
    ImportReport {
        written,
        existing,
        deleted,
    }
}

#[tokio::test]
async fn can_be_repeated() {
    let s = setup().await;
    let mut first = old_block(&s.team, "old", LINE.into());
    first.console_logs = vec![ConsoleLog {
        timestamp: 1,
        level: "info",
        message: "m".into(),
    }];
    let second = old_block(&s.team, "old", LINE.repeat(3));
    let all = vec![first.clone(), second.clone()];
    assert_eq!(
        import(&s.context, vec![first.clone()]).await.unwrap(),
        report(1, 0, 0)
    );
    assert_eq!(
        import(&s.context, all.clone()).await.unwrap(),
        report(1, 1, 0)
    );
    assert_eq!(
        import(&s.context, all.clone()).await.unwrap(),
        report(0, 2, 0)
    );
    // The same twice in one call, and the same id in another recording.
    let other = OldBlock {
        session_id: "other".into(),
        ..first.clone()
    };
    let twice = import(&s.context, vec![other.clone(), other])
        .await
        .unwrap();
    assert_eq!(twice, report(1, 1, 0));
    assert_eq!(s.played("old").await, vec![LINE.trim_end(); 4]);
    let recording = s.get("/old").await;
    assert_eq!(
        (&recording["active_seconds"], &recording["event_count"]),
        (&json!(3.0), &json!(2))
    );
    assert_eq!(recording["recording_duration"], 5.0);

    s.call(Method::DELETE, "/old", None).await;
    assert_eq!(import(&s.context, all).await.unwrap(), report(0, 0, 2));
    assert!(s.played("old").await.is_empty());
}

/// ClickHouse must not take the same rows for those of an insert before.
#[tokio::test]
async fn logs_come_back_after_a_loss() {
    let s = setup().await;
    let mut block = old_block(&s.team, "old", LINE.into());
    block.console_logs = vec![ConsoleLog {
        timestamp: 1,
        level: "info",
        message: "m".into(),
    }];
    for _ in 0..2 {
        import(&s.context, vec![block.clone()]).await.unwrap();
        assert_eq!((s.rows().await.len(), s.log_count().await), (1, 1));
        for table in ["replay_blocks", "replay_console_logs"] {
            let lose = format!("DELETE FROM {table} WHERE team_id = {{team:Int64}}");
            let lose = s.context.clickhouse.statement(lose);
            lose.param("team", s.team.id).execute().await.unwrap();
        }
    }
}

#[tokio::test]
async fn a_missing_file_is_written_again() {
    let s = setup().await;
    let block = old_block(&s.team, "old", LINE.into());
    import(&s.context, vec![block.clone()]).await.unwrap();
    s.blobs.delete(&s.files().await[0]).await.unwrap();
    assert!(s.played("old").await.is_empty());
    for expected in [report(1, 0, 0), report(0, 1, 0)] {
        let done = import(&s.context, vec![block.clone()]).await.unwrap();
        assert_eq!(done, expected);
        assert_eq!(s.played("old").await, [LINE.trim_end()]);
        assert_eq!((s.rows().await.len(), s.files().await.len()), (1, 1));
    }
}

#[tokio::test]
async fn a_live_block_wins() {
    let s = setup().await;
    let live = upload(&s.team, "s", &json!([click(now())]));
    let mut old = old_block(&s.team, "s", LINE.into());
    old.block_id = live.uuid;
    assert_eq!(
        import(&s.context, vec![old.clone()]).await.unwrap(),
        report(1, 0, 0)
    );
    s.store(std::slice::from_ref(&live)).await;
    assert_eq!(
        import(&s.context, vec![old]).await.unwrap(),
        report(0, 1, 0)
    );
    assert_eq!(s.played("s").await, lines(&live));
}

#[tokio::test]
async fn invalid_blocks_write_nothing() {
    let s = setup().await;
    let good = old_block(&s.team, "s", LINE.into());
    for text in [
        "",
        "[\"w\",{}]",
        "[\"v\",{}]\n",
        "[\"w\",3]\n",
        "\n",
        "[\"w\",{},1]\n",
        "x\n",
    ] {
        let bad = old_block(&s.team, "s", text.into());
        let id = bad.block_id;
        let result = import(&s.context, vec![good.clone(), bad]).await;
        assert!(
            matches!(result, Err(ImportError::Invalid { block_id, .. }) if block_id == id),
            "{text}"
        );
    }
    let mut backwards = good;
    backwards.last_timestamp = time(5);
    assert!(import(&s.context, vec![backwards]).await.is_err());
    assert!(s.rows().await.is_empty() && s.files().await.is_empty());
}

/// The stores in `fixtures/migration/recordings`, read as the migration will do it.
#[tokio::test]
async fn blocks_of_posthog() {
    let s = setup().await;
    let root = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/migration/recordings"
    );
    let read = |path: String| std::fs::read(path).ok();
    let expected: Value =
        serde_json::from_slice(&read(format!("{root}/expected.json")).unwrap()).unwrap();
    let mut blocks = vec![];
    for row in expected["index"].as_array().unwrap() {
        let number = |name: &str| row[name][0].as_i64().unwrap();
        let url = row["block_urls"][0].as_str().unwrap_or_default();
        let Some((key, range)) = url
            .strip_prefix("s3://")
            .and_then(|url| url.split_once("?range=bytes="))
        else {
            continue;
        };
        let (from, to) = range.split_once('-').unwrap();
        let range = from.parse::<usize>().unwrap()..to.parse::<usize>().unwrap() + 1;
        let decoded = ["seaweedfs", "minio"].iter().find_map(|store| {
            let file = read(format!("{root}/stores/{store}/{key}"))?;
            snap::raw::Decoder::new()
                .decompress_vec(file.get(range.clone())?)
                .ok()
        });
        let Some(decoded) = decoded else {
            continue;
        };
        for (window, lines) in split_windows(&decoded).unwrap() {
            let session = row["session_id"].as_str().unwrap();
            blocks.push(OldBlock {
                block_id: Uuid::new_v5(&Uuid::NAMESPACE_URL, format!("{url}#{window}").as_bytes()),
                window_id: window,
                first_timestamp: time(number("block_first_timestamps")),
                last_timestamp: time(number("block_last_timestamps")),
                lines,
                ..old_block(&s.team, session, String::new())
            });
        }
    }
    let count = blocks.len();
    assert!(count >= 4);
    assert_eq!(
        import(&s.context, blocks.clone()).await.unwrap(),
        report(count, 0, 0)
    );
    assert_eq!(
        import(&s.context, blocks).await.unwrap(),
        report(0, count, 0)
    );
    for session in ["session-a", "session-b"] {
        let mut windows: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for line in s.played(session).await {
            let (window, mut event): (String, Value) = serde_json::from_str(&line).unwrap();
            unpack(&mut event);
            windows.entry(window).or_default().push(event);
        }
        for events in windows.values_mut() {
            events.sort_by_key(|event| event["timestamp"].as_i64());
        }
        assert_eq!(json!(windows), expected["sessions"][session], "{session}");
    }
}

/// Undoes the SDK's own compression, as the player does.
fn unpack(event: &mut Value) {
    if event.as_object_mut().unwrap().remove("cv").is_none() {
        return;
    }
    let unpack = |value: &mut Value| {
        let Some(text) = value.as_str().filter(|text| !text.is_empty()) else {
            return;
        };
        let bytes: Vec<u8> = text
            .chars()
            .map(|c| u8::try_from(u32::from(c)).unwrap())
            .collect();
        let json = if bytes.starts_with(&[0x1f, 0x8b]) {
            let mut json = vec![];
            std::io::copy(&mut flate2::read::GzDecoder::new(&bytes[..]), &mut json).unwrap();
            json
        } else {
            zstd::decode_all(&bytes[..]).unwrap()
        };
        *value = serde_json::from_slice(&json).unwrap();
    };
    unpack(&mut event["data"]);
    for name in ["adds", "removes", "texts", "attributes"] {
        if let Some(value) = event["data"].get_mut(name) {
            unpack(value);
        }
    }
}
