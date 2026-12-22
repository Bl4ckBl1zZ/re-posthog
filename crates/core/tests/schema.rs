//! Needs the lane's databases: `dev shared up` and `dev lane-db <lane> create`.
#![allow(clippy::unwrap_used)]

use app_core::schema::{migrate_clickhouse, migrate_postgres};
use app_core::testing::{context, new_team, seed};

#[tokio::test]
async fn migrations_can_run_again() {
    let context = context();
    for _ in 0..2 {
        migrate_postgres(&context.postgres).await.unwrap();
        migrate_clickhouse(&context.clickhouse).await.unwrap();
    }
    let teams: i64 = sqlx::query_scalar("SELECT count(*) FROM teams")
        .fetch_one(&context.postgres)
        .await
        .unwrap();
    assert!(teams >= 0);
    let events = context
        .clickhouse
        .statement("SELECT count() FROM events WHERE team_id = -1");
    assert_eq!(events.execute().await.unwrap(), "0\n");
}

#[tokio::test]
async fn events_of_any_date_fit_in_one_insert() {
    let context = context();
    seed(&context).await;
    let team = new_team(&context).await;
    let clickhouse = &context.clickhouse;
    // 131 years, one event per month.
    let rows = "SELECT {team:Int64} AS team_id, generateUUIDv4() AS uuid, 'e' AS event, \
        toDateTime64('1970-01-01', 6, 'UTC') + toIntervalMonth(number) AS timestamp \
        FROM numbers(1572)";
    let insert = |limit: u32| {
        clickhouse
            .statement(format!(
                "INSERT INTO events (team_id, uuid, event, timestamp) {rows}"
            ))
            .param("team", team.id)
            .setting("max_partitions_per_insert_block", limit)
            .execute()
    };
    let refused = insert(100).await;
    assert!(refused.is_err(), "the setting is needed");
    insert(0).await.unwrap();
    let count = clickhouse
        .statement("SELECT count() FROM events WHERE team_id = {team:Int64}")
        .param("team", team.id);
    assert_eq!(count.execute().await.unwrap(), "1572\n");
}

#[tokio::test]
async fn a_new_row_has_a_higher_version_than_a_deleted_one() {
    let context = context();
    seed(&context).await;
    let team = new_team(&context).await;
    let mut versions = vec![];
    for _ in 0..2 {
        let version: i64 = sqlx::query_scalar(
            "INSERT INTO persons (team_id, uuid, created_at) VALUES ($1, $2, now()) RETURNING version",
        )
        .bind(team.id)
        .bind(uuid::Uuid::nil())
        .fetch_one(&context.postgres)
        .await
        .unwrap();
        versions.push(version);
        sqlx::query("DELETE FROM persons WHERE team_id = $1")
            .bind(team.id)
            .execute(&context.postgres)
            .await
            .unwrap();
    }
    assert!(versions[0] > 1_700_000_000_000_000 && versions[1] > versions[0]);
}
