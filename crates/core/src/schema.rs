//! Applies the schemas in `migrations/` at startup. Both can be run again.

use std::io::Read as _;
use std::time::Duration;

use flate2::read::GzDecoder;
use serde::Deserialize;
use sqlx::Connection as _;
use sqlx::migrate::{MigrateError, Migrator};

use crate::clickhouse::{self, ClickHouse, Statement};

static POSTGRES: Migrator = sqlx::migrate!("../../migrations/postgres");

/// In order. Never change a released file: add another one.
const CLICKHOUSE: &[(&str, &str)] = &[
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
        "0005_logs",
        include_str!("../../../migrations/clickhouse/0005_logs.sql"),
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
        "0008_web_columns",
        include_str!("../../../migrations/clickhouse/0008_web_columns.sql"),
    ),
    (
        "0009_person_and_group_index",
        include_str!("../../../migrations/clickhouse/0009_person_and_group_index.sql"),
    ),
    (
        "0010_dollar_properties",
        include_str!("../../../migrations/clickhouse/0010_dollar_properties.sql"),
    ),
    (
        "0011_new_exchange_rates",
        include_str!("../../../migrations/clickhouse/0011_new_exchange_rates.sql"),
    ),
    (
        "0012_logs_copies",
        include_str!("../../../migrations/clickhouse/0012_logs_copies.sql"),
    ),
    (
        "0014_person_columns",
        include_str!("../../../migrations/clickhouse/0014_person_columns.sql"),
    ),
    (
        "0013_sessions",
        include_str!("../../../migrations/clickhouse/0013_sessions.sql"),
    ),
    (
        "0015_session_counts",
        include_str!("../../../migrations/clickhouse/0015_session_counts.sql"),
    ),
];

/// Settings for every insert into `events`. It also fails when the sessions of the events
/// cannot be written, with the events stored or not: a repeated insert adds what is missing.
pub const INSERT_EVENTS: [(&str, u8); 3] = [
    ("max_partitions_per_insert_block", 0),
    ("insert_deduplicate", 1),
    ("deduplicate_blocks_in_dependent_materialized_views", 1),
];

/// This one has rows too.
const RATES: &str = "0004_exchange_rates";
const RATES_ROWS: &[u8] =
    include_bytes!("../../../migrations/clickhouse/0004_exchange_rates.tsv.gz");

/// The rates after those. `tools/exchange-rates` makes both files, for each version anew.
const NEW_RATES: &[u8] =
    include_bytes!("../../../migrations/clickhouse/0011_new_exchange_rates.tsv.gz");

/// The last day for which this version knows what currencies were worth. Later days have
/// the rates of this one.
pub fn exchange_rates_until() -> chrono::NaiveDate {
    let day = include_str!("../../../migrations/clickhouse/0011_new_exchange_rates.day");
    day.trim().parse().unwrap_or_default()
}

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
/// For one statement on tables with years of events.
const STATEMENT_TIME: Duration = Duration::from_secs(12 * 3600);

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

/// Not one of the pool: a lock is kept after an error, and the next try on another
/// connection would wait for it without end. Closing gives it back, and so does a crash.
async fn own_connection(pool: &sqlx::PgPool) -> Result<sqlx::PgConnection, Error> {
    let options = pool.connect_options();
    let connect = sqlx::PgConnection::connect_with(&options);
    match tokio::time::timeout(CONNECT_TIME, connect).await {
        Ok(Ok(connection)) => Ok(connection),
        Ok(Err(error)) => Err(postgres_error(&error, "cannot be used")),
        Err(_) => Err(Error::Away {
            database: POSTGRES_NAME,
            cause: "no answer in time".into(),
        }),
    }
}

pub async fn migrate_postgres(pool: &sqlx::PgPool) -> Result<(), Error> {
    let mut connection = own_connection(pool).await?;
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
///
/// It has no locks either, so Postgres gives one: another process that has read the list
/// of files too early would repeat one of them in the middle of a later one. All that use
/// one ClickHouse database must have the same Postgres database.
pub async fn migrate_clickhouse(
    postgres: &sqlx::PgPool,
    clickhouse: &ClickHouse,
) -> Result<(), Error> {
    let mut lock = own_connection(postgres).await?;
    let result = async {
        let take = "SELECT pg_advisory_lock(hashtextextended('migrate ClickHouse ' || $1, 0))";
        let name = clickhouse.database();
        let taken = sqlx::query(take).bind(name).execute(&mut lock).await;
        taken.map_err(|error| postgres_error(&error, "gives no lock"))?;
        apply_clickhouse(clickhouse, &mut lock).await
    };
    let result = result.await;
    let _ = lock.close().await;
    result
}

async fn apply_clickhouse(
    clickhouse: &ClickHouse,
    lock: &mut sqlx::PgConnection,
) -> Result<(), Error> {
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
    remove_old_sessions(clickhouse, lock).await?;
    let applied = run(
        "SELECT DISTINCT name FROM schema_migrations ORDER BY name",
        "cannot be used",
    )
    .await?;
    let applied = String::from_utf8_lossy(&applied);
    let applied: Vec<_> = applied.lines().collect();
    let last = CLICKHOUSE.iter().map(|(name, _)| *name).max();
    let last = last.unwrap_or_default();
    let is_known = |name: &str| CLICKHOUSE.iter().any(|(known, _)| *known == name);
    if let Some(name) = applied.iter().rev().find(|name| !is_known(name)) {
        let found = format!("migration {name}");
        return Err(unknown(CLICKHOUSE_NAME, &found, last, *name > last));
    }
    right_view(clickhouse, lock, &applied).await?;
    for &(name, file) in CLICKHOUSE {
        if applied.contains(&name) {
            continue;
        }
        // Without the connection there is no lock any more.
        let held = lock.ping().await;
        held.map_err(|error| postgres_error(&error, "has lost the lock"))?;
        let refuses = format!("refuses migration {name}");
        tracing::info!("updating ClickHouse: {name}");
        for statement in statements(file) {
            until_rewritten(clickhouse, lock).await?;
            let done = long_statement(clickhouse, &statement).execute().await;
            done.map_err(|error| clickhouse_error(&error, &refuses))?;
        }
        if name == RATES {
            insert_rates(clickhouse, "exchange_rates", RATES_ROWS, &refuses).await?;
        }
        let insert =
            clickhouse.statement("INSERT INTO schema_migrations (name) VALUES ({name:String})");
        let insert = insert.param("name", name).execute().await;
        insert.map_err(|error| clickhouse_error(&error, &refuses))?;
    }
    renew_rates(clickhouse).await
}

/// Before the first release, 0013 made `sessions` in another form. Everything in it comes from
/// the events, so it is made again: the migration follows, and then a job fills it. Until that
/// is done, queries read the events. 0015 changes both, so it has to follow again.
async fn remove_old_sessions(
    clickhouse: &ClickHouse,
    lock: &mut sqlx::PgConnection,
) -> Result<(), Error> {
    let refuses = "refuses to make the sessions again";
    let run = async |sql: &str| {
        let done = long_statement(clickhouse, sql).execute().await;
        done.map_err(|error| clickhouse_error(&error, refuses))
    };
    let is_old = "SELECT 1 FROM schema_migrations WHERE name = '0013_sessions' AND NOT EXISTS (
            SELECT 1 FROM system.columns
            WHERE database = currentDatabase() AND table = 'sessions' AND name = 'click_url'
                AND type LIKE 'SimpleAggregateFunction%') LIMIT 1";
    if run(is_old).await?.is_empty() {
        return Ok(());
    }
    let held = lock.ping().await;
    held.map_err(|error| postgres_error(&error, "has lost the lock"))?;
    tracing::warn!("the table of sessions has an old form and is made again from the events");
    // The row of the migration is last: a stop before that begins here again.
    for sql in [
        "TRUNCATE TABLE IF EXISTS sessions_ready",
        "DROP VIEW IF EXISTS sessions_from_events SYNC",
        "DROP TABLE IF EXISTS sessions SYNC",
        "ALTER TABLE schema_migrations DELETE \
            WHERE name IN ('0013_sessions', '0015_session_counts') SETTINGS mutations_sync = 2",
    ] {
        run(sql).await?;
    }
    Ok(())
}

/// Makes sessions of the events.
const VIEW: &str = "sessions_from_events";

/// All that these files do to the view, for one with the name `{VIEW}_right`: so it becomes what
/// it is in a new database.
fn view_statements(applied: &[&str]) -> Vec<String> {
    let files = CLICKHOUSE.iter();
    let files = files.filter(|(name, _)| applied.contains(name));
    let all = files.flat_map(|(_, file)| statements(file));
    let all = all.filter(|statement| statement.contains(VIEW));
    all.map(|statement| statement.replace(VIEW, &format!("{VIEW}_right")))
        .collect()
}

/// Whether the view writes to `sessions` of this database, and reads nothing of another one.
/// `made` is its statement as ClickHouse has it, with the database in front of each name.
fn is_own_view(made: &str, database: &str) -> bool {
    let made = made.replace('`', "");
    let name = |text: &str| -> String {
        let end = |c: char| c.is_whitespace() || "(),".contains(c);
        text.split(end).next().unwrap_or_default().to_owned()
    };
    let own = format!("{database}.");
    let target = made.split_once(" TO ").map(|(_, rest)| name(rest));
    let mut sources = made.split("FROM ").skip(1).map(name);
    target.is_some_and(|target| target == format!("{own}sessions"))
        && sources.all(|source| !source.contains('.') || source.starts_with(&own))
}

/// The view knows its tables by the name of their database. Until v0.2.2, `restore.sh` filled
/// `analytics_new` and gave it the name `analytics` then, but the view went on to name
/// `analytics_new`. That worked until ClickHouse looked for this name: after a restart it did
/// not see new events any more, without an error, and after a file that changes the view every
/// insert into `events` failed. So a view that names another database, or is not there at all,
/// is made anew, whatever the reason was, and before any file is applied.
///
/// Nobody knows since when it missed something. So all sessions are made again, by the job that
/// also does it after a migration, and queries read the events until then. This is said before
/// and after: whoever fills the table in between has not seen the right view. The new view is
/// there before the old one goes, and the same event can be added twice.
async fn right_view(
    clickhouse: &ClickHouse,
    lock: &mut sqlx::PgConnection,
    applied: &[&str],
) -> Result<(), Error> {
    let refuses = "refuses to make the view of the sessions again";
    let run = async |sql: &str| {
        let done = long_statement(clickhouse, sql).execute().await;
        done.map_err(|error| clickhouse_error(&error, refuses))
    };
    let statements = view_statements(applied);
    // The file that makes it can still follow.
    let is_made = |sql: &String| sql.trim_start().starts_with("CREATE MATERIALIZED VIEW");
    if !statements.iter().any(is_made) {
        return Ok(());
    }
    let made = format!(
        "SELECT create_table_query FROM system.tables \
         WHERE database = currentDatabase() AND name = '{VIEW}'"
    );
    let made = run(&made).await?;
    if is_own_view(&String::from_utf8_lossy(&made), clickhouse.database()) {
        return Ok(());
    }
    let held = lock.ping().await;
    held.map_err(|error| postgres_error(&error, "has lost the lock"))?;
    tracing::warn!(
        "the view that makes sessions belonged to another database, as after a restore, or was \
         missing. It is made anew, and all sessions are made again from the events"
    );
    let forget = "TRUNCATE TABLE IF EXISTS sessions_ready";
    run(forget).await?;
    run(&format!("DROP VIEW IF EXISTS {VIEW}_right SYNC")).await?;
    for sql in statements {
        run(&sql).await?;
    }
    run(&format!("DROP VIEW IF EXISTS {VIEW} SYNC")).await?;
    run(&format!("RENAME TABLE {VIEW}_right TO {VIEW}")).await?;
    run(forget).await.map(drop)
}

async fn insert_rates(
    clickhouse: &ClickHouse,
    table: &str,
    file: &[u8],
    refuses: &str,
) -> Result<(), Error> {
    let mut rows = vec![];
    let read = GzDecoder::new(file).read_to_end(&mut rows);
    read.map_err(|error| Error::Stuck {
        problem: "this program is damaged: its exchange rates cannot be read".into(),
        cause: Some(error.to_string()),
    })?;
    let insert = clickhouse.statement(format!("INSERT INTO {table} FORMAT TSV"));
    let insert = insert.insert(rows.into(), None).await;
    insert.map_err(|error| clickhouse_error(&error, refuses))?;
    Ok(())
}

/// Brings the rates of this version, unless an earlier start did or a newer version was
/// here. New rows take the place of old ones.
async fn renew_rates(clickhouse: &ClickHouse) -> Result<(), Error> {
    let refuses = "refuses the exchange rates";
    let known = "SELECT toUInt32(joinGet('new_exchange_rates', 'rates', '', toUInt32(0))[1])";
    let known = clickhouse.statement(known).execute().await;
    let known = known.map_err(|error| clickhouse_error(&error, refuses))?;
    let known: u32 = String::from_utf8_lossy(&known).trim().parse().unwrap_or(0);
    let own = exchange_rates_until().format("%Y%m%d").to_string();
    if format!("{known:08}") >= own {
        return Ok(());
    }
    tracing::info!("loading exchange rates until {own}");
    insert_rates(clickhouse, "new_exchange_rates", NEW_RATES, refuses).await
}

/// Not limited like a query. ClickHouse rewrites stored rows in the background, if a
/// statement needs that at all, and new columns can be used at once. So the last statement
/// of a file does not hold up the start, and the others wait in [`until_rewritten`].
fn long_statement<'a>(clickhouse: &'a ClickHouse, sql: &str) -> Statement<'a> {
    let statement = clickhouse.statement(sql).timeout(STATEMENT_TIME);
    statement
        .setting("alter_sync", 0)
        .setting("mutations_sync", 0)
}

#[derive(Deserialize)]
struct Rewrites {
    parts: u64,
    problem: String,
}

/// What ClickHouse is still rewriting, if anything.
async fn rewrites(clickhouse: &ClickHouse) -> Result<Option<Rewrites>, Error> {
    let sql = "SELECT toUInt32(sum(parts_to_do)) AS parts, \
        substring(max(latest_fail_reason), 1, 300) AS problem FROM system.mutations \
        WHERE database = currentDatabase() AND NOT is_done HAVING count() > 0";
    let rows = clickhouse.statement(sql).rows().await;
    let rows: Vec<Rewrites> = rows.map_err(|error| clickhouse_error(&error, "cannot be used"))?;
    Ok(rows.into_iter().next())
}

/// A change of a table is refused while an older one still rewrites the same column, also
/// after a restart in the middle.
async fn until_rewritten(
    clickhouse: &ClickHouse,
    lock: &mut sqlx::PgConnection,
) -> Result<(), Error> {
    let mut seconds = 0_u64;
    while let Some(rest) = rewrites(clickhouse).await? {
        if seconds.is_multiple_of(10) {
            let Rewrites { parts, problem } = rest;
            tracing::info!(%problem, "ClickHouse still has {parts} parts of tables to rewrite");
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        seconds += 1;
        let held = lock.ping().await;
        held.map_err(|error| postgres_error(&error, "has lost the lock"))?;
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use futures::StreamExt as _;
    use futures::future::join_all;

    use super::*;
    use crate::context::Context;
    use crate::testing::context;

    async fn empty(home: &Context) -> ClickHouse {
        let database = format!("schema_{}", uuid::Uuid::new_v4().simple());
        let create = format!("CREATE DATABASE {database}");
        home.clickhouse.statement(create).execute().await.unwrap();
        let config = home.config.clickhouse.clone();
        ClickHouse::new(clickhouse::Config { database, ..config }).unwrap()
    }

    async fn drop(home: &Context, clickhouse: &ClickHouse) {
        let drop = format!("DROP DATABASE {} SYNC", clickhouse.database());
        home.clickhouse.statement(drop).execute().await.unwrap();
    }

    /// Columns, indexes, rows of the list of files, and of the one file with rows.
    async fn state(clickhouse: &ClickHouse) -> String {
        let sql = "SELECT * FROM (
            SELECT table, name, type, default_kind, default_expression FROM system.columns
                WHERE database = currentDatabase()
            UNION ALL SELECT table, name, type_full, expr, '' FROM system.data_skipping_indices
                WHERE database = currentDatabase()
            UNION ALL SELECT DISTINCT 'schema_migrations', name, '', '', '' FROM schema_migrations
            UNION ALL SELECT 'exchange_rates', toString(total_rows), '', '', ''
                FROM system.tables WHERE database = currentDatabase() AND name = 'exchange_rates'
            ) ORDER BY ALL";
        let state = clickhouse.statement(sql).execute().await.unwrap();
        String::from_utf8(state.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn processes_that_start_at_once_take_turns() {
        let home = context();
        for _ in 0..3 {
            let clickhouse = empty(&home).await;
            // A pool for each, as in another process.
            let runs = (0..8).map(async |_| {
                let postgres = sqlx::PgPool::connect_lazy(&home.config.database_url.0).unwrap();
                migrate_clickhouse(&postgres, &clickhouse).await
            });
            for result in join_all(runs).await {
                result.unwrap();
            }
            let count = "SELECT count() FROM schema_migrations";
            let count = clickhouse.statement(count).execute().await.unwrap();
            assert_eq!(count, format!("{}\n", CLICKHOUSE.len()), "each file once");
            drop(&home, &clickhouse).await;
        }
    }

    /// Databases out there have run these files, so a change would never reach them.
    #[test]
    fn released_files_stay_as_they_are() {
        use sha2::Digest as _;

        let folder = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations"));
        let list = std::fs::read_to_string(folder.join("released.txt")).unwrap();
        let lines = list.lines().filter(|line| !line.starts_with('#'));
        for line in lines.filter(|line| !line.is_empty()) {
            let (expected, name) = line.split_once("  ").unwrap();
            let name = name.trim();
            let file = std::fs::read(folder.join(name));
            let file = file.unwrap_or_else(|error| panic!("{name}: {error}"));
            let bytes = sha2::Sha256::digest(&file);
            let found: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            assert_eq!(
                found, expected,
                "{name} is released. Add a new file instead"
            );
        }
    }

    /// An update must not take minutes for each million events. Files that add a column
    /// or an index do not; `DROP`, `MATERIALIZE`, `UPDATE` and changed types do, even
    /// with `IF EXISTS` and nothing to drop.
    #[tokio::test]
    async fn no_file_rewrites_what_is_stored() {
        let home = context();
        let clickhouse = empty(&home).await;
        for sql in statements(CLICKHOUSE[0].1) {
            clickhouse.statement(sql).execute().await.unwrap();
        }
        let row = "INSERT INTO events (team_id, uuid, event, timestamp) \
            VALUES (1, generateUUIDv4(), 'e', now())";
        clickhouse.statement(row).execute().await.unwrap();
        migrate_clickhouse(&home.postgres, &clickhouse)
            .await
            .unwrap();
        let rewrites = "SELECT table, command FROM system.mutations \
            WHERE database = currentDatabase()";
        let rewrites = clickhouse.statement(rewrites).execute().await.unwrap();
        assert_eq!(rewrites, "", "see docs/architecture.md");
        drop(&home, &clickhouse).await;
    }

    /// The ingestion repeats an insert when it got no answer.
    #[tokio::test]
    async fn a_repeated_insert_adds_the_sessions_that_failed() {
        let home = context();
        let clickhouse = empty(&home).await;
        migrate_clickhouse(&home.postgres, &clickhouse)
            .await
            .unwrap();
        let run = async |sql: &str| {
            let answer = clickhouse.statement(sql).execute().await.unwrap();
            String::from_utf8_lossy(&answer).trim().to_owned()
        };
        let insert = async |token: &str| {
            let mut insert = clickhouse.statement(
                "INSERT INTO events (team_id, uuid, event, timestamp, session_id) FORMAT JSONEachRow",
            );
            for (name, value) in INSERT_EVENTS {
                insert = insert.setting(name, value);
            }
            let row = r#"{"team_id": 1, "uuid": "00000000-0000-4000-8000-000000000001",
                "event": "$pageview", "timestamp": "2026-01-01 00:00:00", "session_id": "s"}"#;
            insert.insert(row.into(), Some(token)).await
        };
        run("RENAME TABLE sessions TO away").await;
        insert("a").await.unwrap_err();
        run("RENAME TABLE away TO sessions").await;
        // An error with the first rows, when the events may be stored already.
        run("ALTER TABLE sessions ADD CONSTRAINT never CHECK team_id != 1").await;
        insert("a").await.unwrap_err();
        run("ALTER TABLE sessions DROP CONSTRAINT never").await;
        insert("a").await.unwrap();
        assert_eq!(run("SELECT count() FROM events").await, "1");
        let sessions = run("SELECT count(), sum(length(pages)) FROM sessions").await;
        assert_eq!(sessions, "1\t1", "the repeated insert adds the session");
        insert("a").await.unwrap();
        let sessions = run("SELECT count(), sum(length(pages)) FROM sessions FINAL").await;
        assert_eq!(sessions, "1\t1");
        drop(&home, &clickhouse).await;
    }

    #[tokio::test]
    async fn sessions_of_an_old_form_are_made_again() {
        let home = context();
        let clickhouse = empty(&home).await;
        let migrate = async || {
            migrate_clickhouse(&home.postgres, &clickhouse)
                .await
                .unwrap()
        };
        migrate().await;
        let new = state(&clickhouse).await;
        let run = async |sql: &str| {
            let answer = clickhouse.statement(sql).execute().await.unwrap();
            String::from_utf8_lossy(&answer).trim().to_owned()
        };
        // With the new form nothing happens.
        run("INSERT INTO sessions_ready (ready_at) VALUES (now64(6, 'UTC'))").await;
        migrate().await;
        assert_eq!(run("SELECT count() FROM sessions_ready").await, "1");

        run("DROP VIEW sessions_from_events SYNC").await;
        run("DROP TABLE sessions SYNC").await;
        run("CREATE TABLE sessions (team_id Int64, day Date) ENGINE = MergeTree ORDER BY day")
            .await;
        run("INSERT INTO sessions VALUES (1, today())").await;
        migrate().await;
        assert_eq!(state(&clickhouse).await, new);
        assert_eq!(run("SELECT count() FROM sessions").await, "0");
        assert_eq!(run("SELECT count() FROM sessions_ready").await, "0");
        run(
            "INSERT INTO events (team_id, uuid, event, timestamp, session_id)
             VALUES (1, generateUUIDv4(), 'a', now(), 's')",
        )
        .await;
        assert_eq!(run("SELECT count() FROM sessions").await, "1");

        // Stopped in the middle.
        run("DROP TABLE sessions SYNC").await;
        migrate().await;
        assert_eq!(state(&clickhouse).await, new);
        drop(&home, &clickhouse).await;
    }

    #[test]
    fn a_view_of_another_database_is_noticed() {
        let view = |target: &str, source: &str| {
            format!(
                "CREATE MATERIALIZED VIEW a.sessions_from_events TO {target} (`team_id` Int64) AS \
                 WITH 1 AS place SELECT team_id FROM {source} AS e WHERE e.session_id != \\'\\'"
            )
        };
        assert!(is_own_view(&view("a.sessions", "a.events"), "a"));
        assert!(is_own_view(&view("`a`.`sessions`", "`a`.events"), "a"));
        assert!(is_own_view(&view("a.sessions", "events"), "a"));
        assert!(!is_own_view(&view("a_new.sessions", "a_new.events"), "a"));
        assert!(!is_own_view(&view("a.sessions", "a_new.events"), "a"));
        assert!(!is_own_view(&view("a_new.sessions", "a.events"), "a"));
        assert!(!is_own_view("", "a"));
    }

    /// Its database was filled under another name, as `restore.sh` does it, and the view named
    /// that one for good. Both as v0.2.1 has left it and after the files that came since, and
    /// with a view that ClickHouse has read from its disk since, as after a restart.
    #[tokio::test]
    async fn the_view_of_a_restored_database_is_made_right() {
        let home = context();
        let fresh = empty(&home).await;
        migrate_clickhouse(&home.postgres, &fresh).await.unwrap();
        let views = async |clickhouse: &ClickHouse| {
            let sql = "SELECT replaceAll(create_table_query, currentDatabase(), 'own') \
                FROM system.tables WHERE database = currentDatabase() AND engine = 'MaterializedView'";
            let views = clickhouse.statement(sql).execute().await.unwrap();
            String::from_utf8(views.to_vec()).unwrap()
        };
        let expected = (state(&fresh).await, views(&fresh).await);
        drop(&home, &fresh).await;
        let sessions = CLICKHOUSE
            .iter()
            .position(|(name, _)| *name == "0013_sessions");
        let (before, since) = CLICKHOUSE.split_at(sessions.unwrap() + 1);
        for (is_updated, is_reloaded) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let clickhouse = empty(&home).await;
            let name = clickhouse.database().to_owned();
            let config = clickhouse::Config {
                database: format!("{name}_new"),
                ..home.config.clickhouse.clone()
            };
            let filled = ClickHouse::new(config).unwrap();
            let admin = async |sql: String| home.clickhouse.statement(sql).execute().await.unwrap();
            let apply = async |to: &ClickHouse, files: &[(&str, &str)]| {
                for (name, file) in files {
                    for sql in statements(file) {
                        to.statement(sql).execute().await.unwrap();
                    }
                    let done = format!("INSERT INTO schema_migrations (name) VALUES ('{name}')");
                    to.statement(done).execute().await.unwrap();
                }
            };
            admin(format!("CREATE DATABASE {name}_new")).await;
            let list = "CREATE TABLE schema_migrations (name String, applied_at DateTime \
                DEFAULT now()) ENGINE = MergeTree ORDER BY name";
            filled.statement(list).execute().await.unwrap();
            apply(&filled, before).await;
            admin(format!("DROP DATABASE {name} SYNC")).await;
            admin(format!("RENAME DATABASE {name}_new TO {name}")).await;

            let run = async |sql: &str| {
                let answer = clickhouse.statement(sql).execute().await;
                answer.map(|answer| String::from_utf8_lossy(&answer).trim().to_owned())
            };
            let insert = async |session: &str| {
                run(&format!(
                    "INSERT INTO events (team_id, uuid, event, timestamp, session_id)
                     VALUES (1, generateUUIDv4(), '$pageview', now(), '{session}')"
                ))
                .await
            };
            if is_updated {
                // What v0.2.2 did to such a database.
                apply(&clickhouse, since).await;
                insert("lost").await.unwrap_err();
            }
            if is_reloaded {
                run("DETACH TABLE sessions_from_events").await.unwrap();
                run("ATTACH TABLE sessions_from_events").await.unwrap();
            }
            run("INSERT INTO sessions_ready (ready_at) VALUES (now64(6, 'UTC'))")
                .await
                .unwrap();

            let case = format!("updated: {is_updated}, reloaded: {is_reloaded}");
            let migrate = async || {
                let done = migrate_clickhouse(&home.postgres, &clickhouse).await;
                done.unwrap_or_else(|error| panic!("{case}: {error}"));
            };
            migrate().await;
            // The rates came with a file that ran by hand here.
            let rates = |state: String| -> String {
                let lines = state
                    .lines()
                    .filter(|line| !line.starts_with("exchange_rates\t"));
                lines.collect::<Vec<_>>().join("\n")
            };
            assert_eq!(
                rates(state(&clickhouse).await),
                rates(expected.0.clone()),
                "{case}"
            );
            assert_eq!(views(&clickhouse).await, expected.1, "{case}");
            let count = "SELECT count() FROM sessions_ready";
            assert_eq!(run(count).await.unwrap(), "0", "{case}: all are made again");
            insert("new").await.unwrap();
            let new = "SELECT count(), sum(length(views)) FROM sessions \
                WHERE session_key = cityHash64('new')";
            assert_eq!(run(new).await.unwrap(), "1\t1", "{case}");

            // Now it is right, and stays.
            run("INSERT INTO sessions_ready (ready_at) VALUES (now64(6, 'UTC'))")
                .await
                .unwrap();
            migrate().await;
            assert_eq!(run(count).await.unwrap(), "1", "{case}");
            // Stopped between the last steps.
            run("RENAME TABLE sessions_from_events TO sessions_from_events_right")
                .await
                .unwrap();
            migrate().await;
            assert_eq!(views(&clickhouse).await, expected.1, "{case}");
            assert_eq!(run(count).await.unwrap(), "0", "{case}");
            drop(&home, &clickhouse).await;
        }
    }

    /// What a long update looks like: it goes on in the background, and the next one waits.
    #[tokio::test]
    async fn a_rewrite_is_waited_for() {
        let home = context();
        let clickhouse = empty(&home).await;
        migrate_clickhouse(&home.postgres, &clickhouse)
            .await
            .unwrap();
        let run = async |sql: &str| clickhouse.statement(sql).execute().await.unwrap();
        let row = "INSERT INTO events (team_id, uuid, event, timestamp) \
            VALUES (1, generateUUIDv4(), 'e', now())";
        run(row).await;
        run("SYSTEM STOP MERGES events").await;
        let mut lock = own_connection(&home.postgres).await.unwrap();
        let change = "ALTER TABLE events UPDATE elements_chain = 'a' WHERE 1";
        long_statement(&clickhouse, change).execute().await.unwrap();
        let rest = rewrites(&clickhouse).await.unwrap().unwrap();
        assert_eq!((rest.parts, rest.problem.as_str()), (1, ""));
        let wait = until_rewritten(&clickhouse, &mut lock);
        tokio::pin!(wait);
        let early = tokio::time::timeout(Duration::from_secs(2), &mut wait).await;
        assert!(early.is_err(), "it waits");
        run("SYSTEM START MERGES events").await;
        let done = tokio::time::timeout(Duration::from_secs(60), wait).await;
        done.unwrap().unwrap();
        assert!(rewrites(&clickhouse).await.unwrap().is_none());
        drop(&home, &clickhouse).await;
    }

    #[tokio::test]
    async fn a_crash_gives_the_lock_back() {
        let home = context();
        let clickhouse = empty(&home).await;
        let mut other = own_connection(&home.postgres).await.unwrap();
        let sql = "SELECT pg_backend_pid(), \
            pg_advisory_lock(hashtextextended('migrate ClickHouse ' || $1, 0))::text";
        let (process, _): (i32, String) = sqlx::query_as(sql)
            .bind(clickhouse.database())
            .fetch_one(&mut other)
            .await
            .unwrap();
        let run = migrate_clickhouse(&home.postgres, &clickhouse);
        tokio::pin!(run);
        let early = tokio::time::timeout(Duration::from_secs(1), &mut run).await;
        assert!(early.is_err(), "it waits");
        sqlx::query("SELECT pg_terminate_backend($1)")
            .bind(process)
            .execute(&home.postgres)
            .await
            .unwrap();
        let run = tokio::time::timeout(Duration::from_secs(60), run).await;
        run.unwrap().unwrap();
        drop(&home, &clickhouse).await;
    }

    #[tokio::test]
    async fn rates_come_with_a_newer_version_only() {
        let home = context();
        let clickhouse = empty(&home).await;
        let run = async |sql: &str| clickhouse.statement(sql).execute().await.unwrap();
        let start = async || {
            let done = migrate_clickhouse(&home.postgres, &clickhouse).await;
            done.unwrap();
            let rate = "SELECT joinGet('new_exchange_rates', 'rates', 'EUR', toUInt32(202501))[1]";
            run(rate).await
        };
        assert_eq!(start().await, "0.9625566\n");
        run("INSERT INTO new_exchange_rates VALUES ('EUR', 202501, [7])").await;
        assert_eq!(start().await, "7\n", "nothing to do");
        run("INSERT INTO new_exchange_rates VALUES ('', 0, [20990101])").await;
        assert_eq!(start().await, "7\n", "a newer version was here");
        run("INSERT INTO new_exchange_rates VALUES ('', 0, [20250630])").await;
        assert_eq!(start().await, "0.9625566\n");
        drop(&home, &clickhouse).await;
    }

    /// Stops after each statement of each file, and starts again.
    #[tokio::test]
    async fn every_file_can_be_repeated_from_every_statement() {
        let home = context();
        let whole = empty(&home).await;
        migrate_clickhouse(&home.postgres, &whole).await.unwrap();
        let expected = state(&whole).await;
        drop(&home, &whole).await;
        let mut stops = vec![];
        for (file, (_, sql)) in CLICKHOUSE.iter().enumerate() {
            stops.extend((1..=statements(sql).len()).map(|statement| (file, statement)));
        }
        let stopped = futures::stream::iter(stops).map(async |(file, count)| {
            let clickhouse = empty(&home).await;
            let run = async |sql: &str| clickhouse.statement(sql).execute().await.unwrap();
            run(
                "CREATE TABLE schema_migrations (name String, applied_at DateTime \
                 DEFAULT now()) ENGINE = MergeTree ORDER BY name",
            )
            .await;
            for (name, sql) in &CLICKHOUSE[..file] {
                for statement in statements(sql) {
                    run(&statement).await;
                }
                // Its rows are not what this is about.
                if *name != RATES {
                    run(&format!(
                        "INSERT INTO schema_migrations (name) VALUES ('{name}')"
                    ))
                    .await;
                }
            }
            for statement in &statements(CLICKHOUSE[file].1)[..count] {
                run(statement).await;
            }
            let again = migrate_clickhouse(&home.postgres, &clickhouse).await;
            let name = CLICKHOUSE[file].0;
            again.unwrap_or_else(|error| panic!("{name} after {count}: {error}"));
            assert_eq!(state(&clickhouse).await, expected, "{name} after {count}");
            drop(&home, &clickhouse).await;
        });
        stopped.buffer_unordered(4).collect::<Vec<()>>().await;
    }
}
