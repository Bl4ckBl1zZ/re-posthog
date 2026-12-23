//! Needs the lane's databases: `dev shared up` and `dev lane-db <lane> create`.
#![allow(clippy::unwrap_used)]

use app_core::activity::{Entry, record};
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
    // Tables of this kind cannot be read, only asked for a key.
    let rates = context.clickhouse.statement(
        "SELECT total_rows, joinGet('exchange_rates', 'rates', 'EUR', toUInt32(202402))[29] \
         FROM system.tables WHERE database = currentDatabase() AND name = 'exchange_rates'",
    );
    assert_eq!(rates.execute().await.unwrap(), "45774\t0.9237\n");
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

#[tokio::test]
async fn activity_belongs_to_the_transaction() {
    let context = context();
    seed(&context).await;
    let team = new_team(&context).await;
    let mut transaction = context.postgres.begin().await.unwrap();
    let entry = Entry {
        organization: team.organization_id,
        team: Some(team.id),
        user: None,
        scope: "FeatureFlag",
        item: "7",
        action: "updated",
        detail: serde_json::json!({"fields": ["active"]}),
    };
    record(&mut transaction, entry.clone()).await.unwrap();
    let count = "SELECT count(*) FROM activity_log WHERE team_id = $1 AND item_id = '7'";
    let count = |id| sqlx::query_scalar::<_, i64>(count).bind(id);
    let inside = count(team.id).fetch_one(&mut *transaction).await.unwrap();
    transaction.rollback().await.unwrap();
    let after = count(team.id).fetch_one(&context.postgres).await.unwrap();
    assert_eq!((inside, after), (1, 0));
    let foreign = Entry {
        organization: uuid::Uuid::new_v4(),
        ..entry
    };
    let mut connection = context.postgres.acquire().await.unwrap();
    let foreign = record(&mut connection, foreign).await;
    assert!(
        matches!(foreign, Err(sqlx::Error::Protocol(_))),
        "{foreign:?}"
    );
}

#[tokio::test]
async fn teams_of_parallel_tests_differ() {
    let context = context();
    let tasks = (0..20).map(|_| {
        let context = context.clone();
        tokio::spawn(async move {
            seed(&context).await;
            new_team(&context).await.id
        })
    });
    let mut ids = std::collections::HashSet::new();
    for task in tasks.collect::<Vec<_>>() {
        assert!(ids.insert(task.await.unwrap()));
    }
}
