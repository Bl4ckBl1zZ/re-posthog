//! The way to ClickHouse.

use std::time::Duration;

use app_core::clickhouse::ClickHouse;
use app_core::ids::TeamId;
use app_core::persons::{GroupChange, MergeKind, PersonStore, person_uuid};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::support::{Setup, at, change, merge, object};
use crate::outbox;

pub async fn rows(setup: &Setup, sql: &str) -> Vec<Value> {
    let statement = setup.context.clickhouse.statement(sql);
    let statement = statement.param("team", setup.team());
    let statement = statement.setting("output_format_json_quote_64bit_integers", 0);
    statement.rows().await.unwrap()
}

async fn waiting(setup: &Setup) -> i64 {
    setup
        .number("SELECT count(*) FROM person_outbox WHERE $1 > 0")
        .await
}

fn is_down(setup: &Setup) -> ClickHouse {
    let mut config = setup.context.config.clickhouse.clone();
    // Of this lane, and nobody listens.
    config.url = "http://127.0.0.1:20199".into();
    ClickHouse::new(config).unwrap()
}

const PERSONS: &str = "SELECT toString(id) AS id, properties, version, is_deleted FROM persons
    FINAL WHERE team_id = {team:Int64} ORDER BY id";
const OVERRIDES: &str = "SELECT distinct_id, toString(person_id) AS person_id, version, is_deleted
    FROM person_overrides FINAL WHERE team_id = {team:Int64} ORDER BY distinct_id";

#[tokio::test]
async fn everything_arrives() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let (team, pool) = (setup.team(), &setup.context.postgres);
    let text = "quote \" backslash \\ line\n and é 😀";
    let mut far = change("far", 0, json!({"text": text}));
    far.timestamp = chrono::DateTime::from_timestamp(-90_000_000_000, 0).unwrap();
    setup
        .apply(vec![far, merge("a", 1, "b", MergeKind::Safe)])
        .await;
    let group = GroupChange {
        unread: None,
        type_index: 4,
        key: "acme \\ '".into(),
        set: object(json!({"seats": 5})),
        timestamp: at(7),
    };
    setup.store.apply_groups(team, vec![group]).await.unwrap();
    let (sent, _) = outbox::send(pool, &setup.context.clickhouse).await.unwrap();
    assert_eq!((sent, waiting(&setup).await), (4, 0));

    let persons = rows(&setup, PERSONS).await;
    assert_eq!(persons.len(), 2);
    let far = person_uuid(team, "far").to_string();
    let far = persons
        .iter()
        .find(|person| person["id"] == far.as_str())
        .unwrap();
    let properties: Value = serde_json::from_str(far["properties"].as_str().unwrap()).unwrap();
    assert_eq!(properties["text"], text);
    let overrides = rows(&setup, OVERRIDES).await;
    assert_eq!(overrides[0]["person_id"], json!(person_uuid(team, "a")));
    let groups = "SELECT type_index, group_key, properties, toString(created_at) AS at FROM groups
        FINAL WHERE team_id = {team:Int64}";
    let expected = json!({
        "type_index": 4, "group_key": "acme \\ '", "properties": r#"{"seats":5}"#,
        "at": "2025-06-15 15:06:47.000",
    });
    assert_eq!(rows(&setup, groups).await, [expected]);
    assert_eq!(
        outbox::send(pool, &setup.context.clickhouse).await.unwrap(),
        (0, false)
    );
    setup.finish().await;
}

#[tokio::test]
async fn a_crash_between_insert_and_delete() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let (team, pool) = (setup.team(), &setup.context.postgres);
    setup
        .apply(vec![
            change("p", 0, json!({"n": 1})),
            merge("p", 1, "q", MergeKind::Safe),
        ])
        .await;
    let (ids, _) = outbox::insert(pool, &setup.context.clickhouse)
        .await
        .unwrap();
    assert_eq!(ids.len(), 2);
    // Here it stops. Before the next round there are more changes.
    assert_eq!(waiting(&setup).await, 2);
    setup.apply(vec![change("p", 2, json!({"n": 2}))]).await;
    outbox::flush(pool, &setup.context.clickhouse)
        .await
        .unwrap();
    assert_eq!(waiting(&setup).await, 0);
    let persons = rows(&setup, PERSONS).await;
    assert_eq!(persons.len(), 1);
    assert!(
        persons[0]["properties"]
            .as_str()
            .unwrap()
            .contains(r#""n":2"#)
    );
    assert_eq!(persons[0]["id"], json!(person_uuid(team, "p")));
    assert_eq!(rows(&setup, OVERRIDES).await.len(), 1);
    setup.finish().await;
}

#[tokio::test]
async fn clickhouse_down_only_makes_it_grow() {
    let mut setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let down = is_down(&setup);
    let works = std::mem::replace(&mut setup.context.clickhouse, down);
    let stop = CancellationToken::new();
    let run = {
        let (context, stop) = (setup.context.clone(), stop.clone());
        tokio::spawn(async move { crate::run(context, stop).await })
    };
    for n in 0..30 {
        let started = std::time::Instant::now();
        setup.apply(vec![change("p", n, json!({"n": n}))]).await;
        assert!(started.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(waiting(&setup).await, 30);
    outbox::measure(&setup.context.postgres).await.unwrap();
    assert_eq!(crate::metrics().rows(), 30);
    // The first round can come before the first change. The next one is 2 s later.
    tokio::time::timeout(Duration::from_secs(30), async {
        while crate::metrics().failures() == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("no round failed");
    assert_eq!(waiting(&setup).await, 30);
    assert_eq!(crate::metrics().sent(), 0);
    setup
        .execute(
            "UPDATE person_outbox SET payload = jsonb_set(payload, '{version}',
                 to_jsonb((payload->>'version')::bigint - 100000000)) WHERE $1 > 0",
        )
        .await;
    outbox::measure(&setup.context.postgres).await.unwrap();
    let lag = crate::metrics().lag_seconds();
    assert!((100..160).contains(&lag), "{lag}");
    stop.cancel();
    run.await.unwrap().unwrap();

    setup.context.clickhouse = works;
    let stop = CancellationToken::new();
    let (context, until) = (setup.context.clone(), stop.clone());
    let run = tokio::spawn(async move { crate::run(context, until).await });
    while waiting(&setup).await > 0 {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stop.cancel();
    run.await.unwrap().unwrap();
    assert_eq!(crate::metrics().sent(), 30);
    let persons = rows(&setup, PERSONS).await;
    assert!(
        persons[0]["properties"]
            .as_str()
            .unwrap()
            .contains(r#""n":29"#)
    );
    outbox::measure(&setup.context.postgres).await.unwrap();
    assert_eq!(
        (crate::metrics().rows(), crate::metrics().lag_seconds()),
        (0, 0)
    );
    setup.finish().await;
}

#[tokio::test]
async fn a_row_that_is_committed_late_is_not_missed() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let pool = &setup.context.postgres;
    let insert = |team: TeamId, id: &str| {
        let row = crate::work::override_row(team, id, uuid::Uuid::from_u128(1), 1, false);
        sqlx::query("INSERT INTO person_outbox (kind, payload) VALUES ('override', $1::jsonb)")
            .bind(row)
    };
    let mut late = pool.begin().await.unwrap();
    insert(setup.team(), "late")
        .execute(&mut *late)
        .await
        .unwrap();
    insert(setup.team(), "early").execute(pool).await.unwrap();
    outbox::flush(pool, &setup.context.clickhouse)
        .await
        .unwrap();
    assert_eq!(rows(&setup, OVERRIDES).await.len(), 1);
    late.commit().await.unwrap();
    outbox::flush(pool, &setup.context.clickhouse)
        .await
        .unwrap();
    assert_eq!(rows(&setup, OVERRIDES).await.len(), 2);
    assert_eq!(waiting(&setup).await, 0);
    setup.finish().await;
}

#[tokio::test]
async fn large_rows_go_in_several_rounds() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    // Random text, or Postgres would compress it.
    let mut state = 1_u64;
    let mut noise = || {
        let mut text = String::new();
        while text.len() < 600_000 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            text.push_str(&format!("{:x}", state >> 16));
        }
        text
    };
    let large = (0..40).map(|n| change(&n.to_string(), 0, json!({"x": noise()})));
    let large: Vec<_> = large.collect();
    for some in large.chunks(10) {
        setup.apply(some.to_vec()).await;
    }
    let mut rounds = 0;
    while outbox::send(&setup.context.postgres, &setup.context.clickhouse)
        .await
        .unwrap()
        .0
        > 0
    {
        rounds += 1;
    }
    assert!((2..20).contains(&rounds), "{rounds}");
    let sizes = "SELECT count() AS n, min(length(properties)) > 600000 AS whole FROM persons FINAL
        WHERE team_id = {team:Int64}";
    assert_eq!(rows(&setup, sizes).await, [json!({"n": 40, "whole": 1})]);
    setup.finish().await;
}
