//! Needs the lane's databases: `dev shared up` and `dev lane-db <lane> create`.
#![allow(clippy::unwrap_used)]

use app_core::activity::{Entry, record};
use app_core::clickhouse::{ClickHouse, Config};
use app_core::context::Context;
use app_core::schema::{Error, migrate_clickhouse, migrate_postgres};
use app_core::testing::{context, new_team, seed};

#[tokio::test]
async fn migrations_can_run_again() {
    let context = context();
    for _ in 0..2 {
        migrate_postgres(&context.postgres).await.unwrap();
        migrate_clickhouse(&context.postgres, &context.clickhouse)
            .await
            .unwrap();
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
    // So many partitions would slow down every later change of events in the lane.
    let own = own().await;
    let clickhouse = &own.clickhouse;
    migrate_clickhouse(&own.postgres, clickhouse).await.unwrap();
    // 131 years, one event per month.
    let rows = "SELECT {team:Int64} AS team_id, generateUUIDv4() AS uuid, 'e' AS event, \
        toDateTime64('1970-01-01', 6, 'UTC') + toIntervalMonth(number) AS timestamp \
        FROM numbers(1572)";
    let insert = |limit: u32| {
        clickhouse
            .statement(format!(
                "INSERT INTO events (team_id, uuid, event, timestamp) {rows}"
            ))
            .param("team", 1)
            .setting("max_partitions_per_insert_block", limit)
            .execute()
    };
    let refused = insert(100).await;
    assert!(refused.is_err(), "the setting is needed");
    insert(0).await.unwrap();
    let count = clickhouse
        .statement("SELECT count() FROM events WHERE team_id = {team:Int64}")
        .param("team", 1);
    assert_eq!(count.execute().await.unwrap(), "1572\n");
    own.drop().await;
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

/// Two empty databases of their own.
struct Own {
    postgres: sqlx::PgPool,
    clickhouse: ClickHouse,
    home: Context,
    name: String,
}

async fn own() -> Own {
    let home = context();
    let name = format!("schema_{}", uuid::Uuid::new_v4().simple());
    let create = format!("CREATE DATABASE {name}");
    sqlx::raw_sql(sqlx::AssertSqlSafe(create.clone()))
        .execute(&home.postgres)
        .await
        .unwrap();
    home.clickhouse.statement(&create).execute().await.unwrap();
    let options = home.postgres.connect_options().as_ref().clone();
    let config = Config {
        database: name.clone(),
        ..home.config.clickhouse.clone()
    };
    Own {
        postgres: sqlx::PgPool::connect_lazy_with(options.database(&name)),
        clickhouse: ClickHouse::new(config).unwrap(),
        home,
        name,
    }
}

impl Own {
    async fn sql(&self, sql: &'static str) {
        let done = sqlx::raw_sql(sql).execute(&self.postgres).await;
        done.unwrap();
    }

    async fn postgres_problem(&self) -> String {
        match migrate_postgres(&self.postgres).await {
            Err(error @ Error::Stuck { .. }) => error.public(),
            other => panic!("{other:?}"),
        }
    }

    async fn drop(self) {
        self.postgres.close().await;
        let drop = format!("DROP DATABASE {}", self.name);
        let clickhouse = self.home.clickhouse.statement(&drop).execute().await;
        clickhouse.unwrap();
        let postgres = sqlx::raw_sql(sqlx::AssertSqlSafe(drop));
        postgres.execute(&self.home.postgres).await.unwrap();
    }
}

#[tokio::test]
async fn a_schema_that_does_not_fit_is_named() {
    let own = own().await;
    migrate_postgres(&own.postgres).await.unwrap();
    let add = "INSERT INTO _sqlx_migrations (version, description, success, checksum, \
               execution_time) VALUES (9000, 'later', true, '', 0)";
    own.sql(add).await;
    let newer = own.postgres_problem().await;
    assert!(
        newer.contains("newer version") && newer.contains("9000"),
        "{newer}"
    );

    own.sql("UPDATE _sqlx_migrations SET version = 0 WHERE version = 9000")
        .await;
    let foreign = own.postgres_problem().await;
    assert!(
        foreign.contains("does not know") && foreign.contains("0000"),
        "{foreign}"
    );

    own.sql("DELETE FROM _sqlx_migrations WHERE version = 0")
        .await;
    own.sql("UPDATE _sqlx_migrations SET checksum = 'x' WHERE version = 2")
        .await;
    let changed = own.postgres_problem().await;
    assert!(changed.contains("migration 0002"), "{changed}");

    migrate_clickhouse(&own.postgres, &own.clickhouse)
        .await
        .unwrap();
    let add = "INSERT INTO schema_migrations (name) VALUES ('9000_later')";
    own.clickhouse.statement(add).execute().await.unwrap();
    match migrate_clickhouse(&own.postgres, &own.clickhouse).await {
        Err(error @ Error::Stuck { .. }) => {
            let text = error.public();
            assert!(
                text.contains("newer version") && text.contains("9000_later"),
                "{text}"
            );
        }
        other => panic!("{other:?}"),
    }
    own.drop().await;
}

#[tokio::test]
async fn a_failed_update_does_not_block_the_next_one() {
    let own = own().await;
    own.sql("CREATE TABLE organizations (id int)").await;
    let refused = own.postgres_problem().await;
    assert!(refused.contains("refuses migration 0001"), "{refused}");
    own.sql("DROP TABLE organizations").await;
    // Takes a connection of the pool, so that another one would be next.
    let busy = own.postgres.acquire().await.unwrap();
    let again = migrate_postgres(&own.postgres);
    let again = tokio::time::timeout(std::time::Duration::from_secs(60), again).await;
    again.expect("waits for its own lock").unwrap();
    drop(busy);
    own.drop().await;
}

#[tokio::test]
async fn a_database_that_is_not_there_is_no_problem_of_the_schema() {
    let home = context();
    let options = home.postgres.connect_options().as_ref().clone();
    let away = sqlx::PgPool::connect_lazy_with(options.clone().port(1));
    let away = migrate_postgres(&away).await;
    assert!(matches!(away, Err(Error::Away { .. })), "{away:?}");
    let missing = sqlx::PgPool::connect_lazy_with(options.database("not_there"));
    let missing = migrate_postgres(&missing).await;
    assert!(matches!(missing, Err(Error::Stuck { .. })), "{missing:?}");
    let config = Config {
        url: "http://127.0.0.1:1".into(),
        ..home.config.clickhouse.clone()
    };
    let away = migrate_clickhouse(&home.postgres, &ClickHouse::new(config).unwrap()).await;
    assert!(matches!(away, Err(Error::Away { .. })), "{away:?}");
}
