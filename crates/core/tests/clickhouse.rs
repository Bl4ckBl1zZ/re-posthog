//! Needs the lane's ClickHouse: `dev shared up` and `dev lane-db <lane> create`.
#![allow(clippy::unwrap_used)]

use app_core::clickhouse::Error;
use app_core::testing::context;
use serde::Deserialize;

#[derive(Deserialize, Debug, PartialEq)]
struct Row {
    text: String,
    n: u8,
}

#[tokio::test]
async fn parameters_rows_and_errors() {
    let clickhouse = context().clickhouse;
    let awkward = "'); DROP TABLE x --\t\n\\ \0 é {n:UInt8}";
    let rows: Vec<Row> = clickhouse
        .statement("SELECT {text:String} AS text, {n:UInt8} AS n FROM numbers(2)")
        .param("text", awkward)
        .param("n", 7)
        .rows()
        .await
        .unwrap();
    let row = || Row {
        text: awkward.into(),
        n: 7,
    };
    assert_eq!(rows, [row(), row()]);
    let syntax = clickhouse.statement("SELEC 1").execute().await;
    assert!(
        matches!(syntax, Err(Error::Rejected { code: 62, .. })),
        "{syntax:?}"
    );
    let late = clickhouse.statement("SELECT throwIf(number = 200000) FROM numbers(300000)");
    let late = late.execute().await;
    assert!(
        matches!(late, Err(Error::Rejected { code: 395, .. })),
        "{late:?}"
    );
}

#[tokio::test]
async fn an_insert_with_the_same_token_counts_once() {
    let clickhouse = context().clickhouse;
    let table = format!("test_{}", uuid::Uuid::new_v4().simple());
    let run = |sql: String| clickhouse.statement(sql).execute();
    run(format!(
        "CREATE TABLE {table} (n UInt8) ENGINE = MergeTree ORDER BY n \
         SETTINGS non_replicated_deduplication_window = 10"
    ))
    .await
    .unwrap();
    for token in ["a", "a", "b"] {
        let insert = clickhouse.statement(format!("INSERT INTO {table} FORMAT JSONEachRow"));
        insert
            .insert("{\"n\":1}\n{\"n\":2}\n".into(), Some(token))
            .await
            .unwrap();
    }
    let count = run(format!("SELECT count() FROM {table}")).await.unwrap();
    run(format!("DROP TABLE {table}")).await.unwrap();
    assert_eq!(count, "4\n");
}

#[tokio::test]
async fn arrays_and_size() {
    let clickhouse = context().clickhouse;
    let values = ["", "a'b", "c\\d", "e\tf\n", "\\'", "]", "é,"];
    let rows: Vec<serde_json::Value> = clickhouse
        .statement("SELECT {a:Array(String)} AS a, {n:Array(Int64)} AS n")
        .param_array("a", values)
        .param("n", "[1,2]")
        .rows()
        .await
        .unwrap();
    assert_eq!(rows[0]["a"], serde_json::json!(values));
    let uuids = (0..1000).map(|_| uuid::Uuid::new_v4().to_string());
    let count = clickhouse
        .statement("SELECT length({ids:Array(UUID)})")
        .param_array("ids", uuids)
        .execute()
        .await
        .unwrap();
    assert_eq!(count, "1000\n");
    let large = clickhouse.statement("SELECT length({a:String})");
    let large = large.param("a", "x".repeat(200_000)).execute().await;
    assert!(matches!(large, Err(Error::TooLarge)), "{large:?}");
}

#[tokio::test]
async fn the_read_client_cannot_write() {
    let read = context().clickhouse_read;
    let create = read.statement("CREATE TABLE never (n UInt8) ENGINE = Memory");
    let create = create.execute().await;
    assert!(
        matches!(create, Err(Error::Rejected { code: 164, .. })),
        "{create:?}"
    );
    let raised = read.statement("CREATE TABLE never (n UInt8) ENGINE = Memory");
    assert!(raised.setting("readonly", 0).execute().await.is_err());
    let raised = read.statement("SELECT 1 SETTINGS readonly = 0").execute();
    assert!(raised.await.is_err());
    let limited = read
        .statement("SELECT 1")
        .setting("max_memory_usage", 1 << 20);
    assert_eq!(limited.execute().await.unwrap(), "1\n");
}

#[tokio::test]
async fn timeouts_stop_the_query_and_keep_parameters_out_of_errors() {
    let clickhouse = context().clickhouse;
    let slow = clickhouse
        .statement("SELECT count() FROM numbers(1000000000000) WHERE toString(number) = {e:String}")
        .param("e", "jane@example.com")
        .timeout(std::time::Duration::from_secs(1));
    let error = slow.execute().await.unwrap_err();
    assert!(error.is_temporary(), "{error}");
    assert!(
        !format!("{error} {error:?}").contains("example.com"),
        "{error:?}"
    );
    let mut left = String::new();
    for _ in 0..50 {
        let running = clickhouse
            .statement("SELECT count() FROM system.processes WHERE query LIKE 'SELECT count() FROM numbers(1000000000000)%'");
        left = String::from_utf8_lossy(&running.execute().await.unwrap()).into();
        if left == "0\n" {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    panic!("still running: {left}");
}

#[tokio::test]
async fn refused_values_do_not_reach_the_logs() {
    let clickhouse = context().clickhouse;
    let wrong = clickhouse.statement("SELECT {n:UInt8}");
    let wrong = wrong.param("n", "jane@example.com").execute().await;
    let error = wrong.unwrap_err();
    assert!(matches!(&error, Error::Rejected { message, .. } if message.contains("jane")));
    assert!(!format!("{error} {error:?}").contains("jane"));
}
