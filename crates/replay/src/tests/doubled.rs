//! The same batch is stored twice: ClickHouse remembers the tokens of inserts in a file that
//! a power cut can take away. The rows themselves have to make that harmless.

use app_core::blob::BlobStore;

use super::*;

const TABLES: [&str; 2] = ["replay_blocks", "replay_console_logs"];

/// A database in which doubled rows stay until [`merge`], and a recording in it.
async fn stored() -> (Setup, EmptyDatabase) {
    let mut s = setup().await;
    let empty = EmptyDatabase::create(&s.context).await;
    s.context.clickhouse = empty.clickhouse.clone();
    s.context.clickhouse_read = empty.clickhouse.clone();
    for table in TABLES {
        run(&s, &format!("SYSTEM STOP MERGES {table}")).await;
    }
    let start = now() - 3_600_000;
    let first = json!([
        meta(start, "https://a.example/x"),
        click(start + 1000),
        console(start + 1500, "error", "Broken"),
        console(start + 1500, "warn", "Slow"),
    ]);
    let second = json!([
        click(start + 3000),
        {"type": 3, "timestamp": start + 3500, "data": {"source": 5, "id": 1, "text": "a"}},
        console(start + 4000, "log", "Loaded"),
    ]);
    let uploads = [first, second].map(|items| upload(&s.team, "s", &items));
    s.store(&uploads).await;
    assert_eq!(
        (count(&s, TABLES[0]).await, count(&s, TABLES[1]).await),
        (2, 3)
    );
    (s, empty)
}

async fn run(s: &Setup, sql: &str) -> String {
    let statement = s.context.clickhouse.statement(sql);
    let statement = statement.setting("insert_deduplicate", 0);
    let answer = statement.execute().await.unwrap();
    String::from_utf8(answer.to_vec()).unwrap()
}

/// Of rows, also those that others replace.
async fn count(s: &Setup, table: &str) -> u64 {
    let count = run(s, &format!("SELECT count() FROM {table}")).await;
    count.trim().parse().unwrap()
}

/// All that somebody can see of the recording.
async fn seen(s: &Setup) -> Value {
    let mut seen = vec![json!(s.played("s").await)];
    for path in [
        "",
        "?console_text=broken",
        "/s",
        "/s/blocks",
        "/s/console",
        "/s/console?level=error",
    ] {
        seen.push(s.get(path).await);
    }
    seen.into()
}

async fn double(s: &Setup) {
    for table in TABLES {
        let before = count(s, table).await;
        run(s, &format!("INSERT INTO {table} SELECT * FROM {table}")).await;
        assert_eq!(count(s, table).await, 2 * before, "{table}");
    }
}

async fn merge(s: &Setup) {
    for table in TABLES {
        run(s, &format!("SYSTEM START MERGES {table}")).await;
        run(s, &format!("OPTIMIZE TABLE {table} FINAL")).await;
    }
}

#[tokio::test]
async fn a_batch_that_is_stored_twice_counts_once() {
    let (s, empty) = stored().await;
    let before = seen(&s).await;
    let recording = &before[3];
    assert_eq!(recording["block_count"], 2);
    assert_eq!(recording["event_count"], 7);
    assert_eq!(
        (&recording["click_count"], &recording["keypress_count"]),
        (&json!(2), &json!(1))
    );
    double(&s).await;
    assert_eq!(seen(&s).await, before);

    // An attempt that took too long begins again with a new file.
    let old = s.files().await[0].clone();
    let new = format!("replay/2026-01-01/{}", Uuid::now_v7());
    let data = s.blobs.0.lock().unwrap()[&old].clone();
    s.blobs.put(&new, data).await.unwrap();
    let again = "INSERT INTO replay_blocks SELECT DISTINCT * REPLACE({new:String} AS location) \
                 FROM replay_blocks";
    let again = s.context.clickhouse.statement(again).param("new", &new);
    again
        .setting("insert_deduplicate", 0)
        .execute()
        .await
        .unwrap();
    assert_eq!(count(&s, "replay_blocks").await, 6);
    assert_eq!(seen(&s).await, before);
    s.check_files().await;
    assert_eq!(s.clean(2).await, 0);

    merge(&s).await;
    assert_eq!(
        (count(&s, TABLES[0]).await, count(&s, TABLES[1]).await),
        (2, 3)
    );
    assert_eq!(seen(&s).await, before);
    // One of the files has no rows now, and goes after 30 days. The other one stays.
    assert_eq!(s.clean(2).await, 1);
    s.clean(33).await;
    s.erase(33 * 24).await;
    assert_eq!(s.files().await, [new]);
    assert_eq!(seen(&s).await, before);
    empty.drop().await;
}

#[tokio::test]
async fn a_batch_that_is_stored_twice_can_be_deleted() {
    let (s, empty) = stored().await;
    double(&s).await;
    for table in TABLES {
        run(&s, &format!("SYSTEM START MERGES {table}")).await;
    }
    crate::store::remove_rows(&s.context, s.team.id, &["s".into()], None)
        .await
        .unwrap();
    assert_eq!(
        (count(&s, TABLES[0]).await, count(&s, TABLES[1]).await),
        (0, 0)
    );
    s.erase(25).await;
    assert!(s.files().await.is_empty());
    empty.drop().await;
}
