//! Applies the schemas in `migrations/` at startup. Both can be run again.

use std::io::Read as _;
use std::time::Duration;

use flate2::read::GzDecoder;
use sqlx::Connection as _;
use sqlx::migrate::{MigrateError, Migrator};

use crate::clickhouse::{self, ClickHouse};

static POSTGRES: Migrator = sqlx::migrate!("../../migrations/postgres");

/// In order. Never change a released file: add another one.
const CLICKHOUSE: [(&str, &str); 9] = [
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
    (
        "0006_ai_properties",
        include_str!("../../../migrations/clickhouse/0006_ai_properties.sql"),
    ),
    (
        "0007_custom_properties",
        include_str!("../../../migrations/clickhouse/0007_custom_properties.sql"),
    ),
    (
        "0009_person_and_group_index",
        include_str!("../../../migrations/clickhouse/0009_person_and_group_index.sql"),
    ),
];

/// This one has rows too.
const RATES: &str = "0004_exchange_rates";
const RATES_ROWS: &[u8] =
    include_bytes!("../../../migrations/clickhouse/0004_exchange_rates.tsv.gz");

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The database is not there yet. Trying again helps.
    #[error("{database} does not answer yet: {cause}")]
    Away {
        database: &'static str,
        cause: String,
    },
    /// Somebody has to do something. `problem` is safe to show to anyone.
    #[error("{problem}{}", cause.as_ref().map(|cause| format!(" ({cause})")).unwrap_or_default())]
    Stuck {
        problem: String,
        /// For the log only. Messages about a schema hold no data of events.
        cause: Option<String>,
    },
}

impl Error {
    /// For anyone who asks whether the server is ready.
    pub fn public(&self) -> String {
        match self {
            Self::Away { database, .. } => format!("{database} does not answer yet"),
            Self::Stuck { problem, .. } => problem.clone(),
        }
    }
}

const POSTGRES_NAME: &str = "Postgres";
const CLICKHOUSE_NAME: &str = "ClickHouse";
const CONNECT_TIME: Duration = Duration::from_secs(10);

/// The one who gets this has either gone back to an older version, or uses a database
/// that another program or an unreleased version has written.
fn unknown(database: &str, found: &str, last: &str, is_newer: bool) -> Error {
    let problem = if is_newer {
        format!(
            "{database} was updated by a newer version of this program (it has {found}, this \
             version knows up to {last}). Start the newer version again, or restore the backup \
             from before the update"
        )
    } else {
        format!(
            "{database} has {found}, which this version does not know. It was not made by a \
             release of this program. Use an empty database, or the program that made it"
        )
    };
    Error::Stuck {
        problem,
        cause: None,
    }
}

pub async fn migrate_postgres(pool: &sqlx::PgPool) -> Result<(), Error> {
    // Not one of the pool: sqlx keeps its lock after an error, and the next try on
    // another connection would wait for it without end. Closing gives it back.
    let options = pool.connect_options();
    let connect = sqlx::PgConnection::connect_with(&options);
    let mut connection = match tokio::time::timeout(CONNECT_TIME, connect).await {
        Ok(Ok(connection)) => connection,
        Ok(Err(error)) => return Err(postgres_error(&error, "cannot be used")),
        Err(_) => {
            return Err(Error::Away {
                database: POSTGRES_NAME,
                cause: "no answer in time".into(),
            });
        }
    };
    let result = POSTGRES.run_direct(None, &mut connection, false).await;
    let _ = connection.close().await;
    result.map_err(|error| explain(&error))
}

fn explain(error: &MigrateError) -> Error {
    let last = POSTGRES.iter().map(|one| one.version).max().unwrap_or(0);
    match error {
        MigrateError::VersionMissing(version) => unknown(
            POSTGRES_NAME,
            &format!("migration {version:04}"),
            &format!("{last:04}"),
            *version > last,
        ),
        MigrateError::VersionMismatch(version) => Error::Stuck {
            problem: format!(
                "migration {version:04} in Postgres is not the one of this version. The database \
                 was not made by a release of this program. Use an empty database, or the program \
                 that made it"
            ),
            cause: None,
        },
        MigrateError::Execute(error) => postgres_error(error, "refuses to be updated"),
        MigrateError::ExecuteMigration(error, version) => {
            postgres_error(error, &format!("refuses migration {version:04}"))
        }
        other => Error::Stuck {
            problem: "Postgres cannot be updated, see the log".into(),
            cause: Some(other.to_string()),
        },
    }
}

fn postgres_error(error: &sqlx::Error, what: &str) -> Error {
    if let sqlx::Error::Database(database) = error {
        let code = database.code().unwrap_or_default();
        // Connection lost, out of resources, shutdown or start, deadlock, and a
        // standby that does not write yet.
        let is_temporary = ["08", "53", "57", "58", "40", "55", "25"]
            .iter()
            .any(|class| code.starts_with(class));
        if !is_temporary {
            return Error::Stuck {
                problem: format!("Postgres {what}, see the log"),
                cause: Some(format!("{code}: {}", database.message())),
            };
        }
    }
    if let sqlx::Error::Configuration(_) | sqlx::Error::Tls(_) = error {
        return Error::Stuck {
            problem: "DATABASE_URL cannot be used, see the log".into(),
            cause: Some(error.to_string()),
        };
    }
    Error::Away {
        database: POSTGRES_NAME,
        cause: error.to_string(),
    }
}

/// ClickHouse has no transactions for this. If a file fails half way, it is run
/// again from its start, so every statement must allow that.
pub async fn migrate_clickhouse(clickhouse: &ClickHouse) -> Result<(), Error> {
    let run = async |sql: &str, what: &str| {
        let result = clickhouse.statement(sql).execute().await;
        result.map_err(|error| clickhouse_error(&error, what))
    };
    run(
        "CREATE TABLE IF NOT EXISTS schema_migrations (name String, applied_at DateTime \
         DEFAULT now()) ENGINE = MergeTree ORDER BY name",
        "cannot be used",
    )
    .await?;
    let applied = run(
        "SELECT DISTINCT name FROM schema_migrations ORDER BY name",
        "cannot be used",
    )
    .await?;
    let applied = String::from_utf8_lossy(&applied);
    let applied: Vec<_> = applied.lines().collect();
    let last = CLICKHOUSE.map(|(name, _)| name).into_iter().max();
    let last = last.unwrap_or_default();
    let is_known = |name: &str| CLICKHOUSE.iter().any(|(known, _)| *known == name);
    if let Some(name) = applied.iter().rev().find(|name| !is_known(name)) {
        let found = format!("migration {name}");
        return Err(unknown(CLICKHOUSE_NAME, &found, last, *name > last));
    }
    for (name, file) in CLICKHOUSE {
        if applied.contains(&name) {
            continue;
        }
        let refuses = format!("refuses migration {name}");
        for statement in statements(file) {
            run(&statement, &refuses).await?;
        }
        if name == RATES {
            let mut rows = vec![];
            let read = GzDecoder::new(RATES_ROWS).read_to_end(&mut rows);
            read.map_err(|error| Error::Stuck {
                problem: "this program is damaged: its exchange rates cannot be read".into(),
                cause: Some(error.to_string()),
            })?;
            let insert = clickhouse.statement("INSERT INTO exchange_rates FORMAT TSV");
            let insert = insert.insert(rows.into(), None).await;
            insert.map_err(|error| clickhouse_error(&error, &refuses))?;
        }
        let insert =
            clickhouse.statement("INSERT INTO schema_migrations (name) VALUES ({name:String})");
        let insert = insert.param("name", name).execute().await;
        insert.map_err(|error| clickhouse_error(&error, &refuses))?;
    }
    Ok(())
}

fn clickhouse_error(error: &clickhouse::Error, what: &str) -> Error {
    match error {
        error if error.is_temporary() => Error::Away {
            database: CLICKHOUSE_NAME,
            cause: error.to_string(),
        },
        clickhouse::Error::Rejected { code, message } => Error::Stuck {
            problem: format!("ClickHouse {what}, see the log"),
            cause: Some(format!(
                "{code}: {}",
                message.chars().take(500).collect::<String>()
            )),
        },
        error => Error::Stuck {
            problem: format!("ClickHouse {what}, see the log"),
            cause: Some(error.to_string()),
        },
    }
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
