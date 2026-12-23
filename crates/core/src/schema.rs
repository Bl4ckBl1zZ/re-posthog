//! Applies the schemas in `migrations/` at startup. Both can be run again.

use std::io::Read as _;

use flate2::read::GzDecoder;
use sqlx::migrate::Migrator;

use crate::clickhouse::{self, ClickHouse};

static POSTGRES: Migrator = sqlx::migrate!("../../migrations/postgres");

/// In order. Never change a released file: add another one.
const CLICKHOUSE: [(&str, &str); 6] = [
    (
        "0001_events",
        include_str!("../../../migrations/clickhouse/0001_events.sql"),
    ),
    (
        "0002_replay",
        include_str!("../../../migrations/clickhouse/0002_replay.sql"),
    ),
    (
        "0003_property_columns",
        include_str!("../../../migrations/clickhouse/0003_property_columns.sql"),
    ),
    (
        RATES,
        include_str!("../../../migrations/clickhouse/0004_exchange_rates.sql"),
    ),
    (
        "0004_errors",
        include_str!("../../../migrations/clickhouse/0004_errors.sql"),
    ),
    (
        "0006_ai",
        include_str!("../../../migrations/clickhouse/0006_ai.sql"),
    ),
];

/// This one has rows too.
const RATES: &str = "0004_exchange_rates";
const RATES_ROWS: &[u8] =
    include_bytes!("../../../migrations/clickhouse/0004_exchange_rates.tsv.gz");

pub async fn migrate_postgres(pool: &sqlx::PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    POSTGRES.run(pool).await
}

/// ClickHouse has no transactions for this. If a file fails half way, it is run
/// again from its start, so every statement must allow that.
pub async fn migrate_clickhouse(clickhouse: &ClickHouse) -> Result<(), clickhouse::Error> {
    let run = |sql: &str| clickhouse.statement(sql).execute();
    run(
        "CREATE TABLE IF NOT EXISTS schema_migrations (name String, applied_at DateTime \
         DEFAULT now()) ENGINE = MergeTree ORDER BY name",
    )
    .await?;
    for (name, file) in CLICKHOUSE {
        let done = clickhouse
            .statement("SELECT count() FROM schema_migrations WHERE name = {name:String}")
            .param("name", name);
        if done.execute().await? != "0\n" {
            continue;
        }
        for statement in statements(file) {
            run(&statement).await?;
        }
        if name == RATES {
            let mut rows = vec![];
            let read = GzDecoder::new(RATES_ROWS).read_to_end(&mut rows);
            read.map_err(|error| clickhouse::Error::Unreachable(error.to_string()))?;
            let insert = clickhouse.statement("INSERT INTO exchange_rates FORMAT TSV");
            insert.insert(rows.into(), None).await?;
        }
        let insert =
            clickhouse.statement("INSERT INTO schema_migrations (name) VALUES ({name:String})");
        insert.param("name", name).execute().await?;
    }
    Ok(())
}

/// Splits at `;`. Comments go first, since they may contain one.
fn statements(file: &str) -> Vec<String> {
    let lines = file
        .lines()
        .filter(|line| !line.trim_start().starts_with("--"));
    let sql = lines.collect::<Vec<_>>().join("\n");
    let parts = sql
        .split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty());
    parts.map(str::to_owned).collect()
}
